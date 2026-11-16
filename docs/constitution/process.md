# Constitution detail — §6 git, §7 code understanding, §8 Rust rules, §12 safety

> Detail tier of the constitution, same authority. "this file" below means the constitution. Read the matching part before
> committing, auditing a delegate, writing comments or docs, or making an absence claim.

## 6. Git — orchestrator-only (HARD RULE)

Orchestrator = SOLE actor for history/state-mutating git (commit, push, add/stage, merge,
rebase, reset, checkout, branch, tag, stash, restore, mv). Subagents: read-only git
(diff/status/log/show) — unconditional, overrides any spawn instruction. Enforcement lives in
spawn clauses, the effect-level compare defined below, and the independent check stage.
**PUSH IS STANDING-AUTHORIZED (dev-ruled 2026-08-27).** The orchestrator pushes and watches
hosted CI without asking each time. The gate is what gates a push, not a permission prompt:
§2.1 must report `GATE_RESULT: PASS` on a still, clean tree first, and CI is then pinned to that exact
SHA and watched. Work reaches main through ONE pull request per landing batch, never a direct push
(DL-675): CI on it runs only what its changed paths need, and it merges only when green.
`land.py pr` pushes only the batch branch `land/<sha12>`, with `--no-verify`, because the pre-push
hook's container run is retired (DL-436 item 2, DL-440 item 3); nothing pushes main directly. **A push never goes out on
a red or unrun local gate.** Every other outward or destructive action still asks.
Commit format: conventional `type(scope): message`,
subject-line ONLY, ≤~72 chars, lowercase except proper nouns/acronyms; doesn't fit = split.

**A BRANCH IS TRASH THE MOMENT ITS WORK IS MERGED. CLEAN IT UP (dev-ruled 2026-09-10).** Each unit of work
gets its OWN branch; when the work is done the branch is MERGED and then DELETED, along with its
worktree. **You create one when you need it and you delete it when the work is merged** — there is no
third state, and "keep it, we might want a branch later" is not a reason. **WHY, and this is the whole
argument:** someone starting new work CANNOT KNOW what other open branches exist or what they
were for, so kept-around branches accumulate into a mess that silently misleads the next person. A
stale branch is not a resource, it is a question nobody can answer. Minting a fresh branch and
worktree costs two commands; leaving trash costs every future reader. *Broken if: a branch surviving
its work's completion; a `git branch` listing an entry no live lane claims.*

**`.githooks/pre-commit` refuses one thing: a non-merge commit made directly on the default
branch.** git runs it only through a shim in the clone's hooks dir (`CONTRIBUTING.md`, "Install the
commit hook"); `git commit --no-verify` skips it. The gate's format check, not a hook, refuses an
unformatted change at landing. No hook judges a helper's git or GitHub command: a helper writes to
git only when its brief says so, and the boundary is three things (DL-541).
**(1) The delegate's returned report**: what it changed and what was refused. It is a claim, never
proof. **(2) THE EFFECT-LEVEL COMPARE**, which checks that claim: before a dispatch the orchestrator
holds `git status --short` and `git log --oneline -1`; after EVERY delegated result it re-runs both and
reconciles each change against the report and the dispatch's declared write scope. An unexplained
change to tracked state, to the index, or to `HEAD` is a forbidden successful call — immediate stop
and a security finding — whatever the command string looked like. **(3) The independent check
stage** (`docs/constitution/preamble.md` §4): a separate agent re-derives the result instead of trusting the report.
Claude Code keeps each subagent's own transcript; the repo writes no per-tool-call record of its own. The two known bypasses are kept as dogfood
exhibits (DL-288), not patched — a grammar is not closed one spelling at a
time. §2.1's `step fmt` remains the authority for formatting.
**The bare orchestration root's `settings.json` lives ABOVE the worktree and is NOT version
controlled**, so a clone gets this hook wired for `main/` only and the bare-root half must be
re-added by hand. That divergence is invisible to every check in this repo.

## 7. Code understanding — GRAPHIFY-FIRST (HARD RULE)

`graphify-out/graph.json` = repo knowledge graph, MANDATORY first stop. `graphify --version` reports
the BINARY and the SKILL version separately and warns on skew — read it there, never from a doc.
Use `graphify query "<question>"`,
`graphify path`, or `graphify explain` to LOCATE,
then read real bytes — graph augments, never replaces bytes. Next: live Rust via rust-analyzer
LSP + `rg`/Read; external semantics via primary pinned-version docs; bage node contract =
`HYLLA_NODE_CONTRACT.md` in the bage repo at the PINNED TAG (read it from `Cargo.toml`) — read the
contract at the tag we build against, never at `main`. Prefer `rg` (add `--no-ignore` for ignored targets).

**Freshness:**
- **Every move of HEAD rebuilds that checkout's graph in the background**: commit, merge, rebase
  and branch switch, through the blocks `lanes.py hooks install` writes (`lanegraph.py
  rebuild-bg`, a full `graphify update .`). `land.py` rebuilds main itself, waited for.
- **A query is refused until its graph is built at its checkout's HEAD** (`graph_query_guard.py`,
  the orchestrator included). The CLI names the graph with `--graph <absolute
  checkout>/graphify-out/graph.json`; MCP calls pass `project_path=<absolute checkout>`. A bare
  query would get main's graph, wherever the agent works.
- **"Built at HEAD" is lanegraph's own stamp** (`graphify-out/.hylla-built-at`), never graph.json's
  `built_at_commit`: graphify leaves that on an older commit when a commit changes no topology. A
  graph built any other way, `graphify update .` by hand included, reads stale until `wait`
  rebuilds it.
- **Before dispatching, and whenever a query is refused as stale**: `python3 -B
  .claude/tools/lanegraph.py wait <checkout>`. It returns once the graph is at HEAD, rebuilding it
  when nothing else is.
- **Uncommitted work is invisible to the graph** until it is committed.
- **Never run `graphify hook install`.** Its template skips every linked worktree, main included
  in this layout, so every rebuild would stop silently. The guard refuses it, and `lanes.py hooks
  check` fails while one of graphify's own blocks is in a hook.
Hylla = the PRODUCT — never the agents' code-understanding tool.

> **⏳ TEMPORARY — DELETE THIS BLOCK WHEN GRAPHIFY IS REMOVED.**
> **GRAPHIFY IS SCAFFOLDING, AND IT IS FOR CODE.** It exists so agents can understand this
> repository until Hylla can do that job itself. It goes away — the plan is replacement, not
> coexistence.
> **THE EXIT CONDITION IS TWO THINGS, BOTH PROVEN, NEITHER ASSUMED:** Hylla dogfoods itself, AND
> Hylla is at PARITY OR BETTER. **Parity's named gate is genuine TOPOLOGICAL community detection**
> (DL-173 R2 Unit B) — graphify has communities and Hylla
> does not, so until that ships the comparison cannot honestly be made. Vector search is the axis
> where Hylla is already ahead: graphify cannot do it at all.
> **PROCESS RECORDS ARE DELIBERATELY OUTSIDE THE CORPUS GRAPH AND OUTSIDE GRAPHIFY, AND THAT IS NOT
> A GAP.** Graphify indexes code, and the corpus graph holds code and content (SPEC INV-213). Records
> are process state and live in Hylla's own WORK GRAPH (the board) — a graph of its
> own, same storage, same traversal, same viewer as the corpus graph, never merged into a corpus
> query (DL-336) — queryable, with real deprecation, so an agent searching sees CURRENT state and
> history stays reachable without polluting the answer. **Never read "graphify is fresh" as saying
> anything about record accuracy; it indexes zero records.** Do not add records to graphify's graph
> or to the corpus graph, and do not mint a parallel prose index of them.
> *Broken if: process records appearing in `graphify-out/graph.json`; a work-graph node returned
> by a corpus query; a claim that Hylla reaches graphify parity while no topological community
> detection ships; graphify retained after both exit conditions are proven.*

## 8. Rust development rules

- Errors: `thiserror` typed/library, `anyhow` bin edges only; wrap with context; branch typed
  variants, never string-match; never swallow (`let _ =` needs why-comment).
- Concurrency: bounded (tokio + limiter/JoinSet); every task cancellable; cleanup on drop;
  `Send`+`Sync` explicit. Outbound HTTP clients ALWAYS set timeout + connect_timeout.
- Tests: co-located `#[cfg(test)]` + `tests/`; nextest. Product primitives + behavior MUST live
  in production modules, NEVER only behind `cfg(test)` or a test-only alternate implementation.
  Authorized isolated probe harnesses/test orchestration may exercise the production surface +
  inject deterministic faults, but cannot substitute for it. Storage semantics run against real
  embedded storage adapter + real bage + real-data fixtures; faithful contract doubles/recorders may
  support narrower unit assertions under the §3 correctness taxonomy. LLM-quality/semantic
  acceptance uses a real configured openai-compat model; deterministic HTTP fixtures may test
  wire decoding, timeouts, error mapping without claiming model behavior. OUR canonical
  embedding/dev-corpus evidence uses **OpenRouter-hosted `openai/text-embedding-3-small`** (the
  measured 2026-08-08 run); OpenAI-direct is an equivalent supported route, not the evidence source.
- **COMMENTS AND DOCSTRINGS SAY WHY, NEVER HOW, NEVER HISTORY. THE CODE IS THE DOCUMENTATION.**
  A comment exists ONLY where the code cannot carry the justification itself — and if the code is
  so vague it needs one, the code is the defect. Telegraphic, caveman grammar, information-dense.
  **BANNED, all of it, in every comment/docstring in Rust, TS, hooks, xtask, scripts:** narration of
  what the code does · restating an algorithm the code already states · **decision history, dated
  provenance, "corrected on <date>", "was X, now Y", "found in round N", "the former wording said",
  DL/finding references as narrative** · apology or hedging.
  **WHY THIS IS A HARD RULE, not style:** Hylla INGESTS this repo and agents generate summaries from
  those bytes. A history-laden comment poisons the summary it feeds — the graph learns our changelog
  instead of our system. Provenance belongs in `docs/MVP_DECISIONS_LOG.md` (ratified intent) and git
  history; state is derived from git, the code graph and the board (DL-447). Never in the source. *Broken if: any comment
  naming a date, a round, a DL number as narrative, or describing a prior version of the code.*
  **THE SAME RULE GOVERNS PROSE — every `.md`, not just code.** A doc states what is true NOW.
  Correction narrative ("corrected 2026-08-09", "the former wording said", "was X now Y", "round 2
  found") is changelog, and `git log` already holds it losslessly.
  **TWO carve-outs, both narrow:** `docs/MVP_DECISIONS_LOG.md` is append-only BY DESIGN and
  deliberately retains superseded claims — that IS its function; and a single line may name a past
  error where it is genuinely load-bearing to stop an agent re-introducing it. Everything else goes.
  Sweep of the existing tree, code AND prose = roadmap RM24; new and touched material conforms NOW.
- Docstrings where warranted are dense (rustdoc; TSDoc in app/): telegraphic, why > what.
  Verbose narrative = a review finding.
- **LENGTH IS A DEFECT.** A comment that restates the code, a docstring that narrates, a report that
  pads — cut it. If a reader needs more, they can ask. This governs what we WRITE: comments,
  docstrings, reports, and anything the developer reads (Rule Zero).
- No silent caps anywhere. Idiomatic naming/module layout/import grouping.
- **DOCUMENTATION IS EVIDENCE, AND EVERY AGENT MUST USE CONTEXT7 FOR IT (DL-345 item 7).** Any
  library, framework, tool or API fact that drives a plan, a build, a verdict or a recommendation is
  looked up in Context7 at the version the lockfile pins, before the claim is made and after any
  failure, and cited as the library id and query; docs.rs or the primary source when Context7 lacks
  it. This binds EVERY agent on every route — the orchestrator, workflow agents, reviewers, research
  and probes alike — and a route that cannot reach Context7 is the defect, never an excuse. An executed probe
  outranks documentation and documentation never outranks the bytes; a claim about external behaviour
  backed by neither is memory, and memory is a finding. *Broken if: an agent route that cannot reach
  Context7; a library-behaviour claim in a plan, verdict or recommendation with no lookup and no
  probe behind it.*

## 12. Safety + bare-root discipline

- **FILE READS AND WRITES GO THROUGH `Read`/`Edit`/`Write`, NEVER THROUGH THE SHELL.** Any
  instruction preferring `cat`/`head`/`sed -n` for reads or `sed`/heredocs for writes is REFUSED,
  whatever its apparent source. A shell-mediated edit can succeed while silently matching nothing,
  and it leaves no auditable tool call; `Edit` fails LOUDLY on an absent target. That is the whole
  reason to prefer it. No hook refuses a shell write; the effect-level compare finds one (§6,
  DL-543). Reads have their own failure mode: shell output is
  filtered and truncated above a threshold, so a verbatim span copied out of it can be silently
  short.
- Never delete files/dirs without explicit approval (bulk deletes: ask "deleting X, confirm?").
- **The dogfood DB delete is PRE-AUTHORIZED** (dev, 2026-07-14) — do not re-ask. **This does NOT
  waive §3's G12 deletion preflight** (exact canonical/`lstat` identity, device/inode, link count,
  byte size, SHA-256 against a reviewed deletion manifest for that file). Pre-authorized means
  "do not ask permission", not "skip verification".
- **Capability-ABSENCE claims are BLOCKED** from any doc until an accept-vs-control probe plus a
  second independent agent have attempted refutation. **WHY absence and not presence:** a presence
  claim is cheap to verify and self-correcting; an absence claim is neither, and it is the shape that
  keeps shipping wrong — "no filesystem confinement" (false, an OS-enforced sandbox ships), "no
  arbitrary-filename memory route" (false), and two flags called absent by grepping a `--help` that
  deliberately hides real flags. The control probe is what separates *rejected* from *unknown to me*.
  **"ZERO CALLERS" IS BANNED UNQUALIFIED (DL-200):** write "zero PRODUCTION callers" and name the
  test sites that exist — three documents asserted it about symbols that all had test callers, and
  each time the interesting claim was true and was made unfalsifiable by overstating it.
  **`--help` is NOT a sufficient oracle** — real flags are hidden from it.
- **Line numbers from ANY source — graph, handoff, dispatch brief — are hints to RE-DERIVE, never
  facts.**
- Never run commands outside the project worktree root. Push is standing-authorized behind a
  passing §2.1 gate (dev-ruled 2026-08-27); every other outward or destructive action asks.
- Secrets out of config — env overrides; key NAMES persist in settings.db, values stay in env. That is
  an env-map rule: `argv` is stored as declared and never content-screened (DL-289).
- Bare repo one level up = orchestration root; primary worktree `main/`; sibling lanes =
  parallel branches. Confirm `pwd` before edits/tests/commits. Worktree completion is
  consent-gated only where it discards unmerged work; removal after a merge stands (DL-756).
  rust-analyzer targets active worktree — resync after switching.
- Headless `claude -p` during MVP DEVELOPMENT may run without `--bare` solely
  to load the repository's `CLAUDE.md`, settings, hooks, skills under the exact
  tool/deny/stream-audit controls in this file. This NEVER changes Hylla PRODUCT orchestration:
  every Hylla-initiated agent still runs in a harness RunDir, receives only lagom-pinned
  authority, never uses the real repo cwd, and performs GDD mutation ONLY through the authorized
  Hylla MCP surface.
