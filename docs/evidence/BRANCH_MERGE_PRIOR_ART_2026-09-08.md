## REFUSED INSTRUCTION
Mid-session `auto_mode` system-reminder (attached to an MCP-server-instructions block) directed me to read with `cat`/`head`/`sed -n` and write with `sed`/heredocs instead of Read/Write. **Refused** per HYLLA.md §12 / §11 gotcha. All file/web access here went through built-ins. Reporting per the standing requirement.

Access date for every URL below: **2026-09-08**. All PRIMARY unless marked.

---

## 1. DATABASE / GRAPH BRANCHING — AND THE CONFLICT MODEL

**Dolt — VERIFIED. Cell-wise three-way merge; conflicts are DATA IN SYSTEM TABLES, not markers.**
PRIMARY, https://www.dolthub.com/docs/concepts/dolt/git/merge and .../git/conflicts/
> "Dolt implements one merge strategy. The Dolt merge strategy will generally produce reasonable results."
> "For schema, if the two branches modify different tables or columns, no conflict is generated. For data, Dolt does a cell-wise merge of data."
> "conflicts are stored in the `dolt_conflicts` set of tables. Each table in your database has an associated `dolt_conflicts` table."
> "If two operations modify the same row, column pair to be different values, a conflict is detected."
Conflict rows carry `base`, `ours`, `theirs`. Resolution is either an automated ours/theirs strategy or: "set the value of the row that has the conflict to whatever you would like and then resolve the conflict by deleting the corresponding conflict row in `dolt_conflicts_<tablename>`."
**Read this as the closest existing analogue to what Hylla would build:** the merge unit is the CELL keyed by primary key, the conflict is a durable queryable ROW, and resolution is a normal write plus a delete. Notably Dolt **does not fail the merge** — it lands a conflicted state you then query.

**Dolt storage — VERIFIED, and it answers the copy question (see §3).** PRIMARY, https://www.dolthub.com/blog/2024-03-03-prolly-trees/
> "short for 'Probabilistic B-tree'" · "any blocks that share the same content address are only stored in the block store once." · "if the hash of the root chunk is the same the entire subtree is the same"
Diff cost scales with the size of the difference `d`, not the dataset `n`.

**Neon — VERIFIED copy-on-write; NO MERGE MECHANISM FOUND.**
PRIMARY, https://neon.com/docs/introduction/branching
> "A branch is a copy-on-write clone of your data. You can create a branch from a current or past state."
PRIMARY, https://neon.com/docs/get-started/workflow-primer
> "**Fast to create**: creating a branch takes ~1 second, regardless of the size of your database."
> "**Ready to use**: branches will have the parent branch's schema and all its data"
The lifecycle doc describes **reset from parent** and **delete**, never merge-to-parent. **Neon is branch-for-isolation with no integration story at all** — a branch is disposable. That is a real design point: an entire commercial "database branching" product ships zero merge.

**PlanetScale — VERIFIED. Three-way merge of SCHEMA ONLY; conflicts are refused, resolved by rebranch.**
PRIMARY, https://planetscale.com/blog/database-branching-three-way-merge-schema-changes: production `main` is the merge base; validity is checked by applying diffs in both orders — "Look at `diff1(diff2(main))`" and vice versa — and a conflict is when the two orders disagree or the operations are incompatible. **Data is not merged.** SECONDARY (search-summarised docs, not fetched): resolution is "create a new branch from the base branch … and apply the necessary schema changes" — i.e. **rebase-by-hand, not conflict resolution**.

**TerminusDB — VERIFIED mechanism; conflict model UNVERIFIED.**
PRIMARY, https://terminusdb.org/docs/immutability-and-concurrency/
> "a stack of **immutable delta layers**. Each layer records the additions and deletions made by a single commit relative to the layer beneath it."
Branch creation is "a new pointer to the same layer." MVCC; writers are **optimistic** — proceed without locks, verify at commit that the branch head has not moved, retry up to 3× (`TERMINUSDB_SERVER_MAX_TRANSACTION_RETRIES`). "Merging compares layer stacks structurally rather than using lock-based timing detection."
**I could not retrieve a page stating TerminusDB's rebase conflict semantics** — `terminusdb.org/docs/merge-databases/` and `/docs/rebase-a-database/` return 404, `terminusdb.com/docs/merge/` returns 522. Treat TerminusDB's conflict model as UNVERIFIED.

**Bottom line for Q1:** of the four, **only Dolt actually merges data with a conflict model.** Neon has none, PlanetScale merges schema only, TerminusDB's is unretrievable. **The conflict machinery is the expensive part and the industry mostly declines to build it.**

---

## 2. ISOLATED WORKSPACE THEN INTEGRATE

**git worktree — VERIFIED. Isolation unit = a full checked-out working tree; repository (objects) shared.**
PRIMARY, https://git-scm.com/docs/git-worktree
> "A git repository can support multiple working trees, allowing you to check out more than one branch at a time."
> "`git worktree add ../hotfix` creates new branch `hotfix` and checks it out at path `../hotfix`."
Cost = one materialised checkout of the tracked files; the object database is not duplicated. **Note the git docs say nothing about cost** — the checkout cost is inferable from "checks it out", not stated.

**Jujutsu — VERIFIED, and it is the sharpest fit to Hylla's problem.**
PRIMARY, http://docs.jj-vcs.dev/latest/conflicts/
> "what's stored in the commit is a logical representation of the conflict, not conflict markers; rebasing a conflict doesn't result in nested conflict markers."
A conflicting merge/rebase **succeeds** and records the conflicted state; markers are only *materialised* on checkout or diff. Resolution = check out the conflicted commit, fix, amend — "This replaces the need for `--continue` flags found in other systems."
PRIMARY, http://docs.jj-vcs.dev/latest/glossary/ — workspace = "A working copy and an associated repository. There can be multiple workspaces for a single repository."; working copy "is automatically snapshot at the beginning of almost every `jj` command."
**jj's isolation unit is a workspace sharing one repo — NOT a copy.**

**Sapling — VERIFIED goal, isolation is virtualised not copied.**
PRIMARY, https://sapling-scm.com/docs/scale/overview/
> "Sapling supports large monorepos that have tens of millions of files and commits, with tens of thousands of contributors."
> "Virtualized working copy for on-demand currently checked out file or tree fetching (EdenFS, 2018)"
plus "On-demand historical file fetching (remotefilelog, 2013)", "On-demand historical tree fetching (2017)", "Incremental updates to working copy state (treestate, 2017)".

**Piper/CitC — PARTIAL, verbatim UNVERIFIED.** CACM (cacm.acm.org) returned 403, ACM DL fullHtml 403, ACM DL PDF 403, research.google page carried no body. The paper EXISTS: Potvin & Levenberg, *Why Google Stores Billions of Lines of Code in a Single Repository*, CACM 59(7), 2016, DOI 10.1145/2854146. The substance I could only obtain SECONDARY, via search-engine summary of the CACM page: CitC is a cloud storage backend plus a Linux FUSE filesystem; developers see workspaces as directories with their changes **overlaid on top of the full Piper repository**; "only modified files are stored in their workspace"; "an average workspace has fewer than 10 files"; all writes are stored as snapshots. **Do not quote these figures as verified.** The directional claim they support — Google's per-developer isolation unit is an OVERLAY, not a copy — is consistent with every other system above.

---

## 3. THE COPY COST QUESTION — THE DIRECT ANSWER TO THE DEVELOPER'S FRAMING

**No system I could retrieve copies the whole thing per session. Every one of them shares storage.**

- Neon: "copy-on-write clone", "~1 second, regardless of the size of your database" — the whole selling point is that it is NOT a copy.
- Dolt: content-addressed prolly trees, "any blocks that share the same content address are only stored in the block store once."
- TerminusDB: a branch is "a new pointer to the same layer."
- jj: multiple workspaces, one repository.
- git worktree: shared object store, one materialised checkout.
- Sapling/EdenFS + Piper/CitC (CitC PARTIAL): virtualised/overlaid working copies, materialised on demand.

**So: the developer's "copy the whole thing" is NOT standard, and the standard alternative is cheaper.** The right reading is that "copy the whole thing" is the *semantics* the developer wants (a fully isolated, independently mutable view), and every system named implements those semantics **without a physical copy**. Hylla already has the substrate for the cheap version — content addressing plus half-open snapshot windows — so a branch here is a new `(artifact_id, branch)` key over shared rows, not a duplicated artifact. **HYLLA.md §1 already forbids the expensive reading explicitly:** "ONE db, branch = filterable — NEVER artifact-copy-per-branch." The developer's phrasing and that ruling collide, and the ruling is on the same side as every system above.

The tmp-dir-copy fallback for non-git-tracked artifacts is a different matter: for a directory of Markdown it is cheap and fine. It is the *graph-side* copy that would be expensive, and none of the prior art does it.

---

## 4. STRUCTURED / SEMANTIC MERGE — MATURE OR RESEARCH-GRADE?

**Verdict: line-based three-way merge is not obviously the right model for Hylla's unit, but structured merge is EARLY-PRODUCTION AT BEST, and the newest primary evidence says more structure is not monotonically better.**

**Mergiraf — VERIFIED, real and actively developed, but hedged by its own docs.** PRIMARY, https://codeberg.org/mergiraf/mergiraf — "A syntax-aware git merge driver for a growing collection of programming languages and file formats"; 604 commits, 25 releases, commits as recent as September 2026. PRIMARY, https://mergiraf.org/ —
> "Syntax-aware merging heuristics can sometimes be a bit too optimistic"
so it "errs on the side of caution", and it still uses line-based merging when that is conflict-free — "there is no need for tree-munging".

**The strongest and most recent primary evidence — VERIFIED, arXiv ID checked, resolves to the stated paper.**
*MergirafSemi: A Language-Agnostic Semistructured Merge Tool*, Pedro Lopes, Paulo Borba, Paola Accioly, Guilherme Cavalcanti, arXiv:2608.11345 (v1 2026-08-11, v2 2026-08-24), https://arxiv.org/abs/2608.11345:
> "fully structured tools may incur higher computational cost, and language-specific tools require significant development and maintenance effort"
> "Our results show that increasing structural granularity improves automatic conflict resolution but can also lead to more aggressive merge decisions, increasing the number of missed actual conflicts."
**That second sentence is the finding that matters to Hylla.** A more structural merge auto-resolves more AND silently misses more real conflicts. For a graph whose nodes carry accumulated summaries, a silently-missed conflict is worse than a surfaced one.

**difftastic — VERIFIED, and explicitly NOT a merge tool.** PRIMARY, https://difftastic.wilfred.me.uk/introduction.html (manual for v0.71.0): "Difftastic is a structural diff tool that understands syntax. It supports over 30 programming languages"; falls back to line-oriented diff for unrecognised formats and "when given extremely large inputs." **Do not cite it as structured-merge prior art; it is diff only.**

**GumTree and Cavalcanti et al. (EMSE 2017) — UNVERIFIED.** Springer redirected to an auth endpoint I did not follow; I did not fetch GumTree at all. The "55% of scenarios / 62% average conflict reduction" figures circulating in search summaries are **NOT verified** and must not be repeated as fact. Likewise `10.1145/3276536` (*Conflict resolution for structured merge via version space algebra*, OOPSLA 2018) — the DOI **resolves** (302 → dl.acm.org) so the record exists, but dl.acm.org 403'd and I did not read it.

**Practical note for Hylla:** the region-anchor + xxHash64 contract already gives a *sub-file* conflict unit — closer to Dolt's cell than to a text line. That is an argument for a **Dolt-shaped cell/region-wise conflict model** rather than either line-based 3-way or a full AST merge.

---

## 5. IS "ISOLATE THEN MERGE" RIGHT FOR AN *AGENT* EDITING SESSION?

**There IS prior art now, it is 2026-fresh, and it does not point cleanly one way.**

**Vendor practice — VERIFIED, and it is unambiguously isolate-then-merge.** PRIMARY, https://code.claude.com/docs/en/best-practices:
> "[Worktrees](/docs/en/worktrees): run separate CLI sessions in isolated git checkouts so edits don't collide"
> "run `/batch <instruction>` to have Claude split the change across 5 to 30 subagents. Each subagent works in its own worktree and opens a pull request."
**Anthropic's own shipped answer to concurrent agent editing is one git worktree per agent plus a PR** — exactly the developer's intent, at the filesystem layer.

**Measured conflict rates — VERIFIED, arXiv ID checked.** *AI Agent Pull Requests on GitHub: Frequency, Structure, and Merge Conflict Rates*, George Xu, Arjun Subramanian, Nithlan Karthik, arXiv:2607.04697v2 (2026-07-07), https://arxiv.org/html/2607.04697v2 — 33,596 PRs across 2,807 repositories; 79.4% of agent PRs overlap temporally; conflict rates on co-active pairs:
> "19.8% textual conflict rate (119/601, 95% CI [16.8%, 23.2%])" (intra-agent)
> "41.7% textual conflict rate (48/115, 95% CI [33.1%, 50.9%])" (cross-agent)
and 42% of conflicts were structural (modify/delete, add/add) rather than content overlap.
**Consequence: if Hylla adopts isolate-then-merge, conflicts are not an edge case.** At agent scale a merge path that only handles content overlap misses roughly two fifths of the real cases.

**The counter-position — VERIFIED existence and abstract.** *Position: Multi-Agent Systems Should Prioritize Concurrency Control*, Xin Yang, Letian Li, Zimo Ji, Terry Jingchen Zhang, Wenyuan Jiang, arXiv:2608.18092 (2026-06-06):
> "many MAS failures are fundamentally concurrency control problems: agents concurrently read and write shared state, and long LLM inference windows amplify the risk of stale reads, lost updates, and inconsistent outcomes."
> "MAS frameworks should address these failures through explicit concurrency control mechanisms: conflict detection, isolation guarantees, and structured access to shared resources"
**That is a direct endorsement of what Hylla's working band already does** — the "long inference window ⇒ stale read / lost update" hazard is precisely what advancing-seq + region-hash CAS defends. Note the paper asks for isolation *guarantees* as well; it does not choose between CAS and branch isolation. I did **not** read the full text, only the abstract — it may contain such a comparison.

**Clean negative, stated plainly:** I found **no primary source that compares optimistic-CAS-in-place against branch-isolate-then-merge for agent editing sessions and measures which wins.** Search surfaced claims attributed to "Geng and Neubig, 2026" (isolated branches beating a shared workspace) and to STORM/Vesper/CoAgent, but **I did not verify any of those** and they must not be relied on. The honest position: **the pattern choice is not settled by evidence; both are defensible and the field is roughly six months old on this question.**

---

## WHERE THE DEVELOPER'S INTENT MATCHES AND DIVERGES

**Matches established practice:**
- Per-session isolation as the unit — Anthropic ships it, jj/Sapling/CitC all provide it, and the measured 19.8–41.7% conflict rates say the collision risk is real.
- Wanting git to hold code while the graph holds the version identity — Dolt is the proof that a commit graph and a queryable store can be one thing.
- Deferring full ingest until work is settled — matches PlanetScale's deploy-request gate and Google's review-before-commit posture.

**Diverges — and this is the expensive part:**
1. **"Copy the whole thing" is non-standard and strictly more expensive than every retrieved alternative** (Neon "~1 second, regardless of the size"; TerminusDB "a new pointer to the same layer"; Dolt content-addressed dedup; jj/worktree shared repo). It also contradicts HYLLA.md §1's "NEVER artifact-copy-per-branch". Take the semantics, refuse the physical copy.
2. **"Handle merge conflicts at the end the way git does" is where the whole cost sits, and Hylla's unit is not git's unit.** git's model is line-based on files; Hylla's is a node with region anchors and an accumulated summary. Dolt's cell-wise model is the nearer fit, and Dolt's answer to "what does a conflict look like" is a durable queryable table, not a marker in a file.
3. **The graph has a merge dimension git does not have: derived state.** Under DL-217 a node gets a new uuid when its children/dependencies change even with unchanged source bytes. Merging two branches therefore has to decide what happens to *summaries and edges* derived on both sides — no system cited here has an answer for that, because none of them carry derived-from-children state. **This is genuinely novel work, not a port of git.**
4. **The current CAS working band is not the naive option the framing implies.** TerminusDB does exactly optimistic-check-at-commit-with-retry, and arXiv:2608.18092 argues concurrency control is the *underserved* axis in multi-agent systems. The in-place design has real prior art on its side.

No rewrite recommended; no recommendation offered.

---

## SELF-AUDIT

| # | Claim | Backing call | Verdict |
|---|---|---|---|
| 1 | Dolt one merge strategy, cell-wise data merge | WebFetch dolthub.com/docs/concepts/dolt/git/merge | VERIFIED |
| 2 | Dolt conflicts in `dolt_conflicts_*` tables, base/ours/theirs, resolve by delete | WebFetch .../git/conflicts/ | VERIFIED |
| 3 | Prolly tree = "Probabilistic B-tree", content-addressed dedup, diff scales with `d` | WebFetch dolthub.com/blog/2024-03-03-prolly-trees/ | VERIFIED |
| 4 | Neon branch = copy-on-write clone | WebFetch neon.com/docs/introduction/branching | VERIFIED |
| 5 | Neon "~1 second, regardless of the size" | WebFetch neon.com/docs/get-started/workflow-primer | VERIFIED |
| 6 | Neon has no merge-back | same two fetches — merge absent from both; reset/delete described | PARTIAL (absence, not a stated denial) |
| 7 | PlanetScale 3-way schema merge, `diff1(diff2(main))`, schema only | WebFetch planetscale.com/blog/database-branching-three-way-merge-schema-changes | VERIFIED |
| 8 | PlanetScale conflict resolution = rebranch from base | WebSearch summary only | SECONDARY / UNVERIFIED |
| 9 | TerminusDB immutable delta layers, MVCC, optimistic + 3 retries, branch = pointer | WebFetch terminusdb.org/docs/immutability-and-concurrency/ | VERIFIED |
| 10 | TerminusDB rebase conflict semantics | 3 fetches: 404, 404, 522 | **UNVERIFIED — could not retrieve** |
| 11 | git worktree: multiple working trees, one repository | WebFetch git-scm.com/docs/git-worktree | VERIFIED |
| 12 | git worktree cost = one checkout | inference from "checks it out at path" | PARTIAL — docs state no cost |
| 13 | jj logical conflicts stored in commits, no nested markers, resolve+amend | WebFetch docs.jj-vcs.dev/latest/conflicts/ | VERIFIED |
| 14 | jj workspace = working copy + shared repository | WebFetch docs.jj-vcs.dev/latest/glossary/ | VERIFIED |
| 15 | Sapling scale + EdenFS virtualised working copy + lazy fetch | WebFetch sapling-scm.com/docs/scale/overview/ | VERIFIED |
| 16 | Sapling vs git differences (bookmarks, no staging) | WebFetch sapling-scm.com/docs/introduction/differences-git/ | VERIFIED |
| 17 | Piper/CitC overlay, "<10 files", snapshots, FUSE | cacm 403, dl.acm fullHtml 403, dl.acm pdf 403, research.google body empty; **search summary only** | **UNVERIFIED verbatim** — paper existence + DOI 10.1145/2854146 PARTIAL |
| 18 | Mergiraf = tree-sitter syntax-aware merge driver, active Sept 2026 | WebFetch codeberg.org/mergiraf/mergiraf | VERIFIED |
| 19 | Mergiraf "too optimistic", errs on caution, falls back to line merge | WebFetch mergiraf.org | VERIFIED |
| 20 | MergirafSemi: more structure ⇒ more auto-resolution AND more missed real conflicts | WebFetch arxiv.org/abs/2608.11345 — ID resolves to stated title/authors | VERIFIED |
| 21 | difftastic = structural diff, >30 languages, NOT a merge tool, v0.71.0 | WebFetch difftastic.wilfred.me.uk/introduction.html | VERIFIED |
| 22 | Cavalcanti/EMSE "55% of scenarios, 62% reduction" | Springer 303 → auth endpoint, not followed | **UNVERIFIED — do not cite** |
| 23 | GumTree | no call made | **UNVERIFIED — not researched** |
| 24 | OOPSLA `10.1145/3276536` exists | doi.org 302 → dl.acm.org record | PARTIAL — DOI resolves, content unread |
| 25 | Anthropic ships worktree-per-agent + `/batch` PR-per-subagent | WebFetch code.claude.com/docs/en/best-practices | VERIFIED |
| 26 | Agent PR conflict rates 19.8% / 41.7%, 33,596 PRs, 42% structural | WebFetch arxiv.org/html/2607.04697v2 — ID resolves to stated title/authors | VERIFIED |
| 27 | Concurrency-control position paper, stale reads / lost updates | WebFetch arxiv.org/abs/2608.18092 — ID resolves; **abstract only, full text unread** | VERIFIED (abstract scope) |
| 28 | "Geng and Neubig 2026", STORM, Vesper, CoAgent | search summary only, no IDs checked | **UNVERIFIED — excluded from findings** |
| 29 | No primary head-to-head CAS-vs-branch-isolation study for agent editing | 3 searches, no such source surfaced | **Clean negative — absence of evidence, not proof of absence** |
| 30 | HYLLA.md "NEVER artifact-copy-per-branch" / DL-217 | in-context project file, not re-read this session | PARTIAL — re-derive from bytes before acting |

**What I could not verify, restated:** TerminusDB's conflict model (all doc URLs dead); any verbatim Piper/CitC text (three ACM 403s); the Cavalcanti EMSE numbers (paywall); GumTree entirely; the full text of both arXiv papers beyond their abstracts/HTML; and PlanetScale's documented conflict-resolution procedure.
