# Regression evidence: what merging WIP and lanes did to Hylla

Written by orch (Opus 5.5) on 2026-11-12 for the developer and the next orch. **Evidence, not a decision.** Nothing here has been decided. Read it, check it, then talk with the developer.

## How this was made

- **Method:** one read-only workflow, 5 investigators, each followed by a refuter told to prove its findings wrong. Each agent was an Opus 5.5 subagent.
- **Sources:** git (origin/main f6d6ecd88, every `work/*` branch and worktree), the code, and the board (keyword search).
- **Not done:** no builds, tests, apps or devices. Board and git writes were forbidden.
- **The verdicts:** each finding below carries the refuter's verdict:
  - **confirmed:** it held.
  - **weakened:** the facts held but the framing went too far, or the evidence was thin.
  - **refuted:** none.
- **Labels:** "measured" means read from git, code or board bytes. "Inferred" means reasoned from them. "Not proven" means just that.
- **Full results:**
  - `REGRESSION_EVIDENCE.raw.json`: every finding, every evidence line, every refuter reason.
  - `REGRESSION_EVIDENCE.index.txt`: one line per finding.
  - The workflow run is `wf_d52a2f0e-d61`.
- **Earlier work on the same question:**
  - board card rd-stale-merge-regressions-2026-11-10 (Done), with q-stale-merge-decisions-2026-11-10;
  - rd-ios-fast-then-reverted-2026-11-10;
  - lingering-lanes-2026-11-10 and q-lanes-explained-2026-11-10.

## The short answer

1. **Merges seldom overwrote newer main code line by line.** A sweep of 759 merges reachable from main since Oct 15 found no merge that silently deleted large blocks of newer main code. *Weakened by its refuter:* the check is line-based, so it cannot see a behaviour lost while the lines survive. It also stopped at PR #52; PRs #14 to #57 are not fully checked.
2. **The real damage pattern is different: good fixes were built, measured, then stranded in long-lived, stacked lanes and never merged.** Later, someone redid them in another design, or they were lost. Meanwhile, old WIP lanes did land, carrying stale or half-built work. This holds for:
   - board speed;
   - the phone opening a card;
   - receipts as a field;
   - double delivery of a revealed card.
3. **Landings were giant batches, not small PRs.** These are measured:
   - PR #29: 483 commits, 161 merges, +86,492 lines;
   - PR #14: 341 commits, 129 merges, +72,197 lines;
   - PR #74 (wave 1): 245 commits, 142 merges, +40,291 lines in 246 files.

   Lanes were merged into lanes, again and again. That is the condition for regressions; it is not proof of one.
4. **WIP commits reached main directly.** These are on main:
   - 266c70f6a "recipients, receipts and delivery (wip)", Oct 7: receipt nodes;
   - a4b57bb2b "wip(board): … catch-up work", Oct 31: today's re-send behaviour;
   - 723973fe8 "wip(app): quit flush and phone recovery store", Nov 9;
   - f335c8539, a48df5758 and 4fffe4599, through PR #33.

## Findings by area

### A. Board speed (desktop and phone)

- **The narrow board reads were never merged.**
  - These fixes were built and measured, then never merged:
    - phoneopen, PR #31, 3bb947a01, Nov 5: a card open fell from 71,682 to 29 rows;
    - 67108fe6a: the poll reads only changed cards;
    - boardreads2, PR #43;
    - searchtime-w1, PR #49 (5e236ba94: compact search reads only matching rows; 3d04298a2: opening a card no longer reads its whole column);
    - rcptmeta / W5, the header feed: an unchanged refresh reads 0 rows, and a card open reads 14 rows instead of 28,467.
  - None is an ancestor of origin/main.
  - Main got a different design on Nov 11: the held board view (PR #86, 159930066). Its whole-board callers on main still pay the whole graph:
    - work_board.rs:1006 `link_read`;
    - card_write.rs:408;
    - links.rs:231;
    - search.rs:857;
    - board.rs:290 and :1482.
  - iosheadall's fix for those, 5df32fab2, is not on main.
  - Measured on card ios-slowness-measure-on-main-2026-11-10: about 60,930 rows per phone check on the Nov 4, Nov 6 and main builds.
  - *Verdict: weakened.* The core facts are confirmed. The refuter notes that some narrow reads did land early (a03f5157d Oct 24, 4f2ad6a59 Oct 31), so "never narrow on main" overreaches.
  - *Still broken on main: partly.*
  - Design note: on Nov 8 the developer ruled "retrieve ONLY what is asked for … no cache", with a header feed and a client cache of opened cards. The held view that landed is a server-side design, ruled by orch on Nov 10 without a new developer ruling.
- **PR #33 (board colours) landed a 19-day-old WIP lane** (WIP saves from Oct 23 and Oct 28; lane-into-lane merges of wave1 and helperfe).
  - It added 12,331 lines in 97 files.
  - It gave every card a `getComputedStyle` read and a `MutationObserver` (CardHeader.tsx:150, :157 at dda8b733a).
  - The board already redrew every card on every read, so #33 multiplied an existing cost; it did not create it.
  - PR #90 (28167cdc8) fixed it: 902 card headers drawn per read before, 1 after.
  - *Verdict: weakened:* no A/B run of dda8b733a^1 against dda8b733a was made, so "#33 caused the phone slowness" is not proven by measurement.
  - *Still broken: no.*
- **PR #33 also landed half-built WIP**, from 4fffe4599, Oct 28:
  - a new graph node kind for user reads (UserRead + ReadOf), whose production writer does not exist (it is called only in tests);
  - a live "notice read-sync" setting (MCP `hylla_settings_notice_read_sync_get` and `_set`), with nothing behind it.

  This came after the developer had asked why receipts are whole nodes. *Verdict: weakened (facts hold). Still on main: yes.*
- **W5 dropped main's own fast path inside the lane, and it was caught there.**
  - WIP 7893f8adc removed the boardReader unchanged-mark early return (on main since df12f590f, Oct 4).
  - bb4a53aeb put it back inside the lane.
  - *Confirmed. Not on main, because W5 never landed.*
- **The phone's board copy was saved about once a second.** From 28ade6272 (Oct 12) until PR #90, the phone wrote the whole board copy to its store on every matched read. That is a standing cost, not a merge regression. *Refuter's addition.*

### B. iOS: keeping threads, and LAN/Tailscale speed

- **"Card open reads only its own thread" was never merged.**
  - The fix (Nov 5, PR #31) was promised for the Nov 6 stable and never merged.
  - It got stuck in lane-into-lane merges and was dropped with W5.
  - *Confirmed.* `git branch --contains 3bb947a01` lists only lanes.
- **On main, an opened thread is dropped when the card closes.**
  - The only build that kept threads in memory was WIP 7893f8adc in W5, which never shipped.
  - The disk keep he ruled for was never built on any branch.
  - *Confirmed. Still broken: yes.*
- **"Fast for half a day, then the next stable reverted it."**
  - No phone-path code changed between the stables around it: `git diff --stat b12684fa2 d61bca94e` over app, crates and mobile shows only one test file.
  - The "threads stayed" effect he saw (Nov 6) was most likely accidental: closing a card did not republish the board, and the unchanged-mark skip kept the old copy on screen. It was never a designed thread cache.
  - A merge on Nov 9 removed that accidental effect.
  - The fast window matches a data purge.
  - *Verdict: weakened:* client.ts and types.ts did change between 46d9b42e2 and b12684fa2.
  - *Cause: not proven.* The phone and server build on each side were never confirmed.
- **LAN/Tailscale "fixed, then worse again".**
  - No merge reverted the shipped transport or phone-sync code. The Oct 26-31 phone-link fixes are all on main.
  - The "send only what is new" sync was only partly built, and main has the same partial version today.
  - *Confirmed. Still broken: partly.*
  - Risk the refuter adds: about 2,650 lines of phone transport code (link_commands.rs +1,991) went through three lane-into-lane merges (5da914772, 0475fcffe, 6ddba7bdb) before landing. Nobody has reviewed that carried code as one piece.

### C. Board delivery and read receipts

- **Receipts as a field on the item were ruled twice and never reached main.**
  - Main has written receipt nodes since 266c70f6a (Oct 7, wip). lib.rs:7501 says "A receipt is its own node".
  - The field design lived only in work/rcptmeta, 118 commits ahead of main, and was stacked on two other unlanded lanes (its base 29cbe6d4d merges work/phoneopen into work/boardreads2). So it could never land small.
  - *Verdict: weakened (core facts confirmed). Still on main: yes. Nothing was reverted.*
- **The fix for double delivery of a revealed card (chandupe) is not on main.**
  - It sits in open PR #34 (head 8c769d91d) and on 14 lanes.
  - `git cherry` marks all 3 commits as missing.
  - *Confirmed. Still broken: yes.*
- **Items lose their Delivered receipt when the channel closes part-way through a batch.**
  - On main, board_channel.rs:1413-1423 returns on `TransportClosed` before `delivered_batch(&handed)`.
  - The fix (`SendAndReceipt`, `finish_delivery`) lives only on lanes.
  - *Confirmed. Still broken: yes.*
- **Today's flood of about 80 old items after the restart is the catch-up contract working against items orch never acknowledged.**
  - Every ack returned `written: true`, so none of these items had a receipt.
  - The catch-up came in as WIP a4b57bb2b (Oct 31).
  - No merge reverted an earlier flood fix.
  - *Confirmed.*
  - The opposite symptom is still open: card board-delivered-not-seen-after-reconnect-2026-11-05 says items were *not* re-sent after `/mcp`. So delivery after a reconnect does not behave the same way every time.
  - Card board-catchup-floods-old-unacked-items-2026-11-12.
- **The commits that removed receipts from the poll digest never reached main.**
  - These are boardreads2 commits. Their functions (`cards_thread_head_at`, `cards_touched_at`, `node_versions_at`, `runs_head_at`) and their cost tests exist nowhere on main.
  - *Verdict: weakened (stronger than stated).*
- **A board read-cost guard test was deleted.**
  - 13063b6ef deleted it "for the receipts wave" on work/wave1, then wave1 landed (PR #74).
  - It was never restored.
  - *Verdict: weakened:* it was never on main before, so main did not delete it. It is still missing.

### D. The git sweep: merges that overwrote main

- **PR #74 put back about 2,200 lines of Python tooling.**
  - PR #74 (wave 1, Nov 10 00:11) put about 2,200 lines of stale Python tooling (6 files under `.claude/tools`) back on main. That was two days after the nopython ruling removed it.
  - PR #77 removed it again at 10:28.
  - *Confirmed. This is a clear "old lane code undid a ruling" case. Fixed now.*
- **PR #52 (srcauth) dropped main's privacy stopgap.**
  - The lane's merge of main resolved conflicts by dropping main's same-day privacy stopgap.
  - Main now has a checked replacement.
  - *Confirmed as superseded, not lost.*
  - A comment is stale: board_channel.rs:3073-3074 still says that check has not landed.
- **The "twicebase would remove 3,345 lines" claim was wrong.**
  - It compared two-dot instead of three-dot diffs.
  - The lane's own change is +164/-0.
  - *Confirmed.*
- **Open lanes.**
  - No unmerged lane's own change deletes large amounts of main code.
  - *Weakened:* work/composescroll's own change removes the sideways-phone send warning that fix 88d961bd8 added. That is a real behaviour loss waiting in an open lane.
- **Other risks in open lanes:**
  - unlanded "-mergewip" and "-wipsave" snapshot refs on origin, from Nov 6:
    - origin/work/boardsearch2-mergewip, composescroll-mergewip, webkitfirst-mergewip, rcptmeta-mergewip;
    - embedwrite-wipsave, gateghapi-wip, searchtime-w1wip;
  - threeaxes and perfmeasure are mid-merge with unmerged big_board.rs and reads.rs. A resolution toward the lane would lose main's bulk path from 42931af94. Not checked in this pass.

### E. Board versus code, and the WIP inventory

- **Done cards whose fix is not on main.**
  - Many such cards were found earlier: eleven were moved to Blocked, and one of those fixes is now on main.
  - Examples: 1a3d363ac, b726073de, 8d2bdb0ea and edf2326eb ("a card edit reports its embedding outcome", Nov 4) are all off main.
  - *Weakened:* the refuter sampled git only, not the board. And 253 Done cards cite no commit, so this method cannot check them.
- **wt-cardpatch holds old copies of work main already has.**
  - It has 1,211 lines of uncommitted work (25 modified files, 6 untracked), 510 commits behind main, and the worktree is locked. These are older copies of the card-patch tool main already has.
  - *Confirmed.* Merging it would bring old code back.
- **Lane inventory.** The full list of every `work/*` branch and worktree (in main, unlanded, or dangerous) is in `REGRESSION_EVIDENCE.raw.json`, area `board-vs-code-and-wip`.
- **Uncommitted work reported tonight:**
  - wt-stableguard (b-oai3): only audit.db guarded, not safe to land;
  - wt-threeaxes (b-oai1): the offline replay decoder, half-done;
  - wt-readwait (b-an1): a timing test, +84 lines.
- **Committed but unlanded tonight:**
  - work/rustix 60b057c44 (security fix; its ci-job was red under load);
  - iosheadall 0ab7e7d92;
  - mountwarm fd6740561;
  - phonesmoke d88fe081a;
  - W3 slowingest (several test fixes).

## What this evidence does not settle

- **Cause of the iOS "fast then reverted" report:** not proven. The phone and server builds on each side were never confirmed.
- **Behaviour lost with lines kept:** a line-based sweep cannot find it. PRs #14 to #57 were not fully swept.
- **Done cards with no commit:** 253 of them are unchecked.
- **Mid-merge lanes:** threeaxes and perfmeasure were not checked.
- **The 2,650 lines of phone transport code carried through three lanes:** nobody has reviewed it as one piece.
- **Runtime proof:** no builds, tests or devices were run. Everything here is read from git, code and the board.

## For the next orch

You are not told what to do. Check this file against git and the board yourself, then talk with the developer before anything is decided. That includes how far back to go, which lanes become board cards, and what is kept.
