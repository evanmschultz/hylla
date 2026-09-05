Audit complete. Findings below; the dispatch named no findings-file path, so I am returning them in this reply (raw reductions retained at `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/fcf05181-429b-441a-bb91-2ac868aa1179/scratchpad/audit.py`, `audit2.py`, `tally.py`).

**REFUSED INSTRUCTION:** the "While auto mode is active" shell-preference block arrived in the MCP-server-instructions envelope of my first tool result. I refused it and used Read/Grep for all file access, Bash only to run the checker and my own reductions. It is invisible to `.claude/agent-audits`, so this line is the only evidence it was delivered.

**BLOCKED (one call):** `sed -E` in a pipeline was DENIED at the permission layer — *"Permission to use Bash with command ... has been denied."* I did not route around it; I re-derived the same tally with a Python reduction in the scratchpad.

**TREE NOT QUIET.** `git status --short` was clean at session start and now shows ` M app/src-tauri/src/lib.rs`, ` M crates/hylla-log/src/lib.rs`, `?? app/src-tauri/tests/log_refusal.rs`. I made no edits. A concurrent builder is live, and it moved a checker count under me (29 read `problems=314` then `312`; three later runs agree at 312). **The checker's verdict is a function of the live worktree, so a count taken during a build wave is not reproducible.**

---

## PER-CASCADE TABLE

Live records only (subdirs counted separately, right column). Statuses: pend / inprog / blocked / complete / failed.

```
dir                                recs  pend inpr blk  cmpl fail  subdir-json
00-2026-08-09-pdfcaps                63    33   0   0     2   28   superseded=1
01-2026-08-09-t0-eviction           109    25   0   0    40   44   -
02-2026-08-09-demo-flag               0     0   0   0     0    0   superseded=8
03-2026-08-10-emb-batch             240    61   1   1   118   59   -
04-2026-08-24-doc-consol              0     0   0   0     0    0   superseded=24
05-2026-08-24-tooling                30    22   0   0     0    8   -
06-2026-08-24-gate-fix               24     3   0   0    18    3   superseded=1
07-2026-08-24-seal-enforce          134    26   0   0    94   14   deferred=9
08-2026-08-24-seal-migrate           29    27   0   0     0    2   superseded=3
09-2026-08-25-toolgate              136    70   0   0    57    9   superseded=14
10-2026-08-26-mcp-vector            459    12   0   7   288  152   superseded=10
11-2026-08-27-gdd-reach              18     0   1   0     8    9   -
12-2026-08-27-mvp-parallel           49     5   2   0    26   16   -
13-2026-08-27-d25-slice              17     1   1   0     9    6   -
14-2026-08-28-temporal-proof        491   258   0   0    68  165   superseded=5
15-2026-08-28-capability-mint        78     2   1   0    47   28   -
16-2026-08-28-community-detection    41    20   1   0    10   10   superseded=1
17-2026-08-28-mv-defects            318    49   1   1   177   90   -
18-2026-08-29-d25                   412    67   3   1   209  132   -
19-2026-08-30-embed-split           285    91   4   0    19  171   -
20-2026-08-30-temporal-range         70    38   0   0     3   29   -
21-2026-08-31-run-assembly           12     5   1   0     2    4   -
22-2026-08-31-web-ingest             37    24   1   1     4    7   -
23-2026-08-31-cascade-writes        170    35   1   0    78   56   deferred=17
24-2026-08-31-lsp-ingest             32    22   1   0     3    6   -
25-2026-08-31-doc-ingest-defects     48     6   0   0    19   23   -
26-2026-08-31-tool-doc-parity        24     5   1   0    11    7   -
27-2026-08-31-size-goal              20     2   0   0    11    7   -
28-2026-08-31-prompt-templates      187    73  14   0    34   66   -
29-2026-09-01-endpoint-validity     139    14   5   0    87   33   -
30-2026-09-02-spawn-marker-scope     24    18   0   0     1    5   -
31-2026-09-02-e2e-corpus-race       204    38   0   1   103   62   qa-scratch=0
TOTAL                              3900  1052  39  12  1546 1251   93 outside validation
```

Two cascades (`02-demo-flag`, `04-doc-consol`) have **zero live records** — everything, including `04`'s cascade ROOT, sits under `superseded/`. FORMAT.md:47-51 already names this as the unbounded bypass; the measured figure is now **93 records outside all validation**, up from the 76 that doc records.

KIND totals: `qa-falsification` 1397 · `qa-proof` 1201 · `build` 1066 · `plan` 98 · `probe` 58 · `seal` 35 · `research` 16 · `audit` 13 · `closeout` 9 · `human-verify` 6 · `retro` 1.

**35 seals across 32 cascades** — `26-tool-doc-parity` has 4, `27-size-goal` and `30-spawn-marker-scope` have 2 each, violating FORMAT.md:249 "exactly ONE `kind: seal` node per cascade". **One `retro` node in 3,900 records**, in `01-t0-eviction`. §12:1358 makes the retro the reason the records exist; it has been run once in 32 cascades.

Outcome verdicts: SUPPORTED 1336 · REFUTED 991 · SHIPPED 147 · SPLIT 27 · NOT-SUPPORTED 25 · SUPERSEDED 21 · SEALED 19 · LANDED 15 · BLOCKED 14 · DEAD 12, plus ~20 more one-off tokens. **The verdict vocabulary is not closed and nothing checks it.** 66 nodes are `complete` with no `outcome` at all.

10 dangling `blocked_by` edges, all from `09-toolgate/TG-C2`, pointing at build-QA twins for `TG-F33`…`TG-F37` that were never minted.

---

## DISPATCHABLE-BUT-UNDISPATCHED (22)

`kind=build`, `status=pending`, every `blocked_by` id resolving to a `complete` or `failed` node. Against 381 pending build nodes still genuinely blocked.

```
03-emb-batch        EB-B1c              risky=F   write DTO carries the batch budget end to end
03-emb-batch        EB-B4k              risky=F   env-lock scan sees indirect readers
09-toolgate         TG-EXPAND-P         risky=T   parameter expansion re-evaluating its value
09-toolgate         TG-F1               risky=F   gate suite must not write the live cascade tree
09-toolgate         TG-F26              risky=T   source reads payload from a file the gate never sees
09-toolgate         TG-F7               risky=F   undecodable payload must still deny
17-mv-defects       MD-21               risky=T   e2e embedding declaration re-spelled in TypeScript
17-mv-defects       MD-27p              risky=F   remedy marker is one constant in the storage port
17-mv-defects       MD-27v              risky=F   working-stamped enrichment submit refused
17-mv-defects       MD-32               risky=F   unparseable payload is an unknown actor
17-mv-defects       MD-36               risky=F   paste-me remedy graded by whether it names our binary
18-d25              D25-SPECCITE        risky=F   no comment cites a SPEC section that moved
23-cascade-writes   CW-N29              risky=F   audit digest git-mutation flag breaks on metachars
26-tool-doc-parity  TDP-LOCK-b          risky=F   parity lock docstrings overclaim
26-tool-doc-parity  TDP-MARK            risky=F   marker-carrying set is what production carries
29-endpoint-valid   EV-3b               risky=F   endpoint-read coverage GUARD
29-endpoint-valid   EV-3g               risky=F   open-node set is an id-only read
29-endpoint-valid   EV-3m               risky=T   session-less R tool refuses working-band pin
29-endpoint-valid   EV-3n               risky=F   CLI graph source stops second-guessing storage
29-endpoint-valid   EV-3s               risky=F   read-only-view refusal reaches MCP as a tagged error
29-endpoint-valid   EV-CASDRIFT         risky=F   typed variant for the non-CAS refusals
29-endpoint-valid   EV-OVERLAP-VEC-b    risky=F   non-overlap universal rests on caller discipline
```

**CAVEAT, and it cuts against the number.** `blocked_by` is the only ordering primitive (§7:964), so by the system's own rule these 22 are dispatchable. But the checker independently FAILs 33 nodes in `03`, 24 in `17` and 18 in `29` with *"build droplet is not transitively `blocked_by` the seal"*. **Some of these read as dispatchable precisely because the seal edge that should gate them is missing** — DL-212's barrier is absent from the record, not satisfied. Three of the 22 are RISKY (`TG-EXPAND-P`, `TG-F26`, `MD-21`, `EV-3m` — four) and so need both lenses plus an executed probe before they move.

`CW-N29` is the widened git-mutation digest flag HYLLA.md §6 names as owed, and `TG-EXPAND-P`/`TG-F26` are the queued gate-bypass exhibits. **The three known-live security gaps are all sitting in the dispatchable pile.**

---

## COMPLETE BUILD NODES WITHOUT BOTH BUILD-QA TWIN OUTCOMES (72 of 549)

477 complete build nodes carry both twin outcomes. 72 do not — DL-213 violations that `check_nodes.py` FAILs on.

```
no twin RECORD at all (12):
  07 SE-B29, SE-B30 · 11 GR-B2 · 15 CM-10-B, CM-5-DOC
  17 MD-29, MD-30, MD-31 · 25 DD-DOC-FIX10 · 26 TDP-NAME, TDP-SPAN
  29 EV-1-FIX6-DOC, EV-EDGE-OVERLAP

one twin record missing (5):
  18 D25-CRED(no proof) · 26 TDP-SURF(no fals) · 27 SZ-WIRE(no fals), SZ-WIRE2(no proof)

twins exist, ONE OR BOTH NEVER RETURNED A VERDICT (55):
  03 EB-B4, EB-B4t
  06 GF-B5
  07 SE-B13, SE-B17, SE-B18, SE-B22, SE-B24, SE-B25
  09 TG-F5, TG-F6, TG-F11, TG-F13, TG-F14, TG-F16, TG-F17, TG-F18, TG-F19,
     TG-F20, TG-F21, TG-F22, TG-F23, TG-F24, TG-F25
  12 MP-RANK-2
  17 MD-9, MD-33, MD-35, MD-37, MD-39, MD-40, MD-41, MD-42, MD-VEC
  18 D25-SEED-FIX
  23 CW-N24
  25 DD-DOC-FIX9
  27 SZ-DOC
  28 PT-S0-FIX5-DOC
  29 EV-3q, EV-OVERLAP
  31 ECR-3, ECR-5, ECR-6, ECR-7, ECR-9, ECR-10, ECR-11, ECR-12, ECR-37,
     FE-2, FE-3, FE-4, HS-2, HS-7
```

The `09-toolgate` block (14 of 44 build nodes) and the `31-e2e-corpus-race` block (14 of 67) are the two concentrations. `31` is the most recent cascade, so this is not only historical drift — it is the current working pattern.

---

## IN_PROGRESS (39)

Every one of these claims to be live right now. **21 are `kind: plan`**, which under §1's spine means a planner is mid-decomposition.

```
plan (21):   11 GR · 12 MP · 13 TS · 16 CD · 18 D25-ASM, SRC-6, SRC-7
             19 ES, ES-PROV, ES-WIRE, ES-XFORM · 21 RA · 22 WI · 23 CW
             24 LI-F · 26 TDP · 28 PT, PT-C, PT-G, PT-P, PT-S, PT-W · 29 EV
build (13):  12 MP-READ-FIX · 28 PT-S0, PT-S0-FIX, PT-S0-FIX2, PT-S0-FIX3,
             PT-S0-FIX4, PT-S0-FIX5, PT-S0-FIX7-SPLIT, PT-S0-SPLIT-SCOPE
             29 EV-2-CORRELATION, EV-2-SCOPE-AXES
seal (1):    15 CM-SEAL
qa (4):      03 EB-B4t-build-qa-falsification · 17 MD-9-build-qa-proof
             29 EV-3q-build-qa-proof, EV-3q-build-qa-falsification
```

`28-prompt-templates` alone holds 14 in_progress including 9 concurrent build droplets on one seam (`PT-S0` and eight `PT-S0-FIX*` successors). `15-capability-mint/CM-SEAL` is a **seal stuck in_progress since 2026-08-28** — a seal is a barrier, so nothing downstream of it can legitimately move while it sits there. `11-gdd-reach/GR` and `12-mvp-parallel/MP` are plans in_progress since 08-27. **Given that only one builder is live in the worktree right now, the overwhelming majority of these 39 are stale, not running.** Nothing in the record distinguishes the two states — there is no heartbeat, no dispatch timestamp, no owning agent id on the node.

---

## RISKY WITHOUT SOL/CODEX EVIDENCE

498 nodes carry `risky: true`. Searching the node's own outcome/evidence/comments plus its four QA twins for `\bsol\b|codex`: **185 have Sol evidence, 313 do not.**

The 313 is dominated by never-dispatched pending work (`28` 51, `18` 31, `19` 27, `14` 18), where absence is expected. The load-bearing figure is **57 RISKY `build`/`plan`/`probe` nodes that reached a TERMINAL status (`complete` or `failed`) with no Sol trace anywhere in their record bundle** — DL-140 requires both lenses before a RISKY unit closes:

```
01 T0-D1-a(complete), T0-D1-c, T0-D2-b1, T0-D2-b2, T0-D2-c, T0-D2-d1,
   T0-D2-d2, T0-D2-e1, T0-P0(complete)
03 EB-B4f, EB-P1(complete)
05 TL-B1, TL-B2
09 TG-F21, TG-F22, TG-F23, TG-F24, TG-F25   (all complete)
10 MV-B4-c(c), MV-B6e, MV-D-c(c), MV-P1(c), MV-V-a2(c)
11 GR-B1 · 12 MP-ENV
14 TP-2-A-8e, TP-2-A-8e-3, TP-2-A-8e-4, TP-2-A-8f-2a, TP-2-A-8f-2b, TP-2-A-8f-2c
17 MD-18(c), MD-19(c), MD-20(c), MD-3b(c)
18 D25-CRED-PROBE(c), D25-P1, D25-P1B(c), D25-R3c, D25-REDACT4d, D25-REDACT4e,
   D25-REDACT4i, D25-REDACT4j(c), D25-S-P2(c), D25-S1, D25-S2, D25-S3, D25-WIRE
29 EV-1-FIX(c), EV-EDGE-OVERLAP(c)
31 ECR-4(c), ECR-13(c), ECR-34(c), FE-1, HS-1, HS-2(c), HS-3
```

Of these, **24 are `complete`** — RISKY work accepted on one lens. The `09-toolgate` five (`TG-F21`…`TG-F25`) are the same nodes that also lack build-QA twin verdicts, so they are doubly uncovered.

Counterweight: **363 nodes carry the literal `OPUS FALLBACK` declaration**, concentrated in `18` (94), `10` (62), `03` (40), `17` (38), `31` (35). DL-140 requires that declaration in the verdict's first line when `codex exec` is unavailable, so the policy's escape hatch is being used and *declared* at scale. **The 57 above are the ones with neither a Sol trace nor a fallback declaration** — silent single-lens acceptance, not declared fallback.

---

## RESIDUALS

**280 nodes** carry `declared residual` or `RESIDUAL` in an outcome verdict, evidence string, or comment; **356 total occurrences**. By cascade: `18` 45 · `17` 41 · `10` 35 · `03` 33 · `29` 20 · `31` 18 · `07` 17 · `28` 17 · `19` 10 · `01` 9 · `09` 9 · `23` 7 · `25` 5 · `26` 4 · `27` 2 · `15` 2 · one each in `06 13 14 20 21 22`.

**This is the largest single body of deferred-defect information in the repo and it has no index.** `docs/DEFERRED.md` is the declared home for routed unknowns (§12:1326), but a residual declared in a `comment` body is reachable only by grepping 4.9 MB of prose. Nothing checks that a declared residual was ever routed anywhere.

---

## COMMENTS

**4,357 comments across 3,900 records.** Mean body 1,126 chars, median 495, max 23,990, min 23. **Total 4,904,915 characters (~4.9 MB, on the order of 1.2M tokens).** The mean-vs-median gap (2.3×) says the distribution is long-tailed: the evidence lives in a few very large comments, and the median comment is a half-page.

---

## check_nodes.py — FIVE MOST ACTIVE DIRECTORIES

```
dir                              nodes  qa_nodes  problems  advisories  RESULT
03-2026-08-10-emb-batch            240       162      1244          88  RED
07-2026-08-24-seal-enforce         134        89      2376           3  RED
17-2026-08-28-mv-defects           318       224       513          13  RED
23-2026-08-31-cascade-writes       170       117       767          18  RED
29-2026-09-01-endpoint-validity    139        84       312          10  RED
```

**All five RED. 5,212 problems total.** Deterministic across three re-runs of `29` (312, 312, 312) once the worktree stopped moving.

The counts are dominated by ONE rule, quadratically. Top FAIL categories:

```
07: 964 "both write '.claude/skills/cascade/check_nodes.py' with NO blocker between"
    828 same for check_nodes_test.py · 213 + 177 "both build" variants
03: 381 "both write 'crates/hylla-llm/src/guard.rs' with NO blocker"
    141 hylla-fe-api/src/lib.rs · 132 "both build" guard.rs
23: 480 node_test.py · 152 "both build" node_test.py
17: 140 hylla-mcp/src/tools/enrich.rs · 33 "both build"
29:  63 sweep_wiring_c*.rs · 26 vector.rs · 24 apply.rs
```

**The file-overlap rule is O(n²) in droplets touching one file, so a 40-droplet cascade on `check_nodes.py` mints ~800 problems for what is one structural fact.** The signal-bearing FAILs are buried under it:

- **SPLIT VERDICT at build-QA** — 9 in `07` (SE-B9, B10, B23, B28, B33, B35, B36, B37, B38), 11 in `17`, 6 in `23`, 14 in `29`. §5.4:841 is explicit that one lens refuting IS the verdict. **40 nodes stand `complete` while their own falsification twin refuted them.**
- **seal coverage** — 33 in `03`, 24 in `17`, 18 in `29` build droplets not transitively blocked by their seal (DL-212 barrier absent from the record).
- **12 in `07`**: QA twin `UNRUN (no outcome verdict; status 'pending') while its target is complete`.
- Advisories cluster on two shapes: prose citations whose code-shaped neighbour is no longer in the cited bytes (~15 in `03` alone, e.g. `EB-R3d` citing `devserver.rs:497` beside `Cascade::standard` where those lines are empty), and `validation_plan names no falsifier that must be RUN and go RED` (6 in `29`, 6 in `17`). Plus 12 unstruck `OWED NON-WRITABLE FIELD EDIT` comments in `23` and 2 in `29` — corrections to create-only fields that only the orchestrator can apply, and nobody has.

---

## IS THIS A USABLE RESUME SURFACE?

**Partly — it is an excellent audit surface and a poor resume surface, and the two are being conflated.** What a fresh agent CAN learn in ten minutes is real and hard-won: `ls docs/cascades` sorts 32 cascades into the order work actually happened (FORMAT.md:22-24), the per-file layout survives concurrent lanes with no index to corrupt, `blocked_by` mechanically yields the 22 dispatchable droplets above in one pass, and `check_nodes.py` gives a machine verdict per directory. That is more than most projects have. What the agent CANNOT learn in ten minutes is **where the project is**, and the evidence is specific. (1) **Nothing distinguishes live from stale**: 39 nodes are `in_progress`, one builder is actually running, and no field — no timestamp, no dispatching agent id, no heartbeat — separates the two, so the honest read of `in_progress` is "unknown". (2) **`complete` does not mean verified**: 72 complete build nodes lack a twin verdict, 40 more stand complete over a refuting falsification twin, 66 are complete with no outcome at all, and 24 RISKY nodes closed with neither a Sol trace nor an `OPUS FALLBACK` declaration. (3) **The verdict channel is saturated**: 5,212 problems across five directories, ~85% of them one O(n²) file-overlap rule, so RED carries no triage information and the 40 split verdicts are invisible without a reduction script. (4) **The knowledge is in prose, not fields**: 4.9 MB of comments hold 356 residual declarations, every "why this failed", and every re-scoping ruling, none of it indexed, none of it routed anywhere a checker can see; `git log`-style state must be reconstructed by reading. (5) **93 records sit under `superseded/`, `deferred/` and `qa-scratch/` outside all validation**, including two entire cascades whose live record count is zero — FORMAT.md:47 already calls this bypass "bounded by discipline alone" and the measured count has grown from 76 to 93. (6) The methodology never actually specifies a resume procedure: §12 says persist on every transition and §13 of HYLLA.md points a restarting session at `docs/HANDOFF.md` §0-START, so **the cascade records are explicitly NOT the resume surface — HANDOFF is** — and the records' one designed consumer, the cascade-end `retro` node, exists exactly once in 3,900 records. The concrete gap is small and mechanical: a per-cascade rollup (dispatchable ids, in_progress-with-age, split verdicts, twin-less completes, unrouted residuals) computed on demand rather than reconstructed by every fresh agent. Everything in that rollup is already in the records; nothing surfaces it.

**VERDICT: findings.** Severity per DL-139 — **BLOCKING:** 40 `complete` nodes over a refuting falsification twin; 24 RISKY nodes closed single-lens with no fallback declaration; `15/CM-SEAL` a barrier stuck in_progress for 8 days. **MAJOR:** 72 complete build nodes without both twin verdicts; 66 complete without any outcome; 10 dangling `blocked_by` edges in `09-toolgate/TG-C2`; 3 cascades with more than one seal; 93 records outside validation. **MINOR:** unbounded outcome-verdict vocabulary; 14 unstruck `OWED NON-WRITABLE FIELD EDIT` comments; drifted prose citations. **Read-only git observed throughout; no tracked file, node record or source file was modified by me.**
