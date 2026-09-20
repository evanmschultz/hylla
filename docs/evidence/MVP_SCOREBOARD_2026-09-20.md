# MVP scoreboard — 2026-09-20, at commit `42d235fb`

Built from four things that cannot drift:
the tests that are red on purpose, the bytes, one executed test run, and one run of the real app.
Not from the handoff document. The handoff's own foundation numbers are wrong (§2).

---

## 1. THE ONE-SCREEN ANSWER

**Every piece of the loop exists. The loop does not close.**

1. Ingest a repo once — works. Ingest it twice — refused. Ingest's own language server writes `Cargo.lock` into the repo, so the second run sees a dirty tree.
2. The graph has no "calls" edges. Nothing knows that one function calls another. Five languages, all red.
3. Nothing starts enrichment. No button, no command. So every summary is empty.
4. Empty summaries means nothing is embedded as a summary — so vector search, the thing we are ahead on, has nothing to search.
5. Search is in the product but shows 18 identical rows and hides the file path.
6. No person can start a workflow, and a fresh install could not run one anyway — no agent routes are seeded, and all three harness profiles have a null MCP seed.
7. The kanban, where you answer the agent's question, has no way in on desktop.
8. Nothing tells a first-time user that the graph, the corpus or the kanban exist.

Fix 1, 3, 5, 6 and 7 and one person can run the loop on one machine.
Fix 2 and 4 and the loop is worth running.

---

## 2. WHAT IS ACTUALLY DONE

### Told it was unbuilt — it is built

- **The graph view is reachable on desktop.** Cmd-K → "Open graph" (`app/src/modules/command-palette/commands.ts:291`). An earlier audit called it unreachable. That was wrong for the graph. It is right for the kanban.
- **The embedding "facet" column exists** — `content` / `summary`, with a check constraint, in the primary key (`crates/hylla-storage-libsql/src/vector.rs:131,135`). Two red-test reasons say "no facet column". They are wrong. The only real gap is that summaries are not embedded when submitted.
- **Durable agent tool-call rows are being written right now.** The write half is live (`crates/hylla-mcp/src/lib.rs:1003,1025`). It is the read side that has no query surface.
- **Answering an agent's question is real code**, not a placeholder: it checks the card, the question, the gate state and the deadline before it writes, then resumes the run (`crates/hylla-fe-api/src/card_answer.rs`).
- **Crash recovery has executed proof on two of three legs** — GDD (`crates/hylla-gdd/src/coordinator.rs:406-451`) and enrichment (`crates/hylla-enrich/src/ready.rs:346-389`), both dropping and reopening a real on-disk database.
- **Secrets never reach disk, proven at the byte level.** The column was not guarded, it was removed, and on-disk tests confirm it.
- **A deleted node's search vector dies with it** — proven against a real on-disk database, on two different delete routes, plus a guard that walks the source at run time so a new delete route cannot skip it.
- **No silent caps anywhere on any surface.** Hunted; found none.
- **1045 tests pass** across ingest, storage, search and enrichment (3 skipped, all network or a PDF fixture, none of them invariant tests).

### Told it was done — it is a stub

- **12 of 16 admin tools always error.** Prompt groups (4), harness profiles (3), agent routes (2), workflow upsert and list (2), prompt list (1). They are registered and documented, and every call returns an internal error.
- **Prompt groups, workflow definitions and agent routes are editable from neither surface.** The desktop command exists. The HTTP route exists. Zero UI calls either. Confirmed: searching the app source for those command names exits with no matches.
- **The PDF safety limits cannot be declared.** A complete, tested declaration path sits in `crates/hylla-config/src/pdf_gate.rs` with no production caller, while the real code uses compiled constants (`crates/hylla-doc/src/loader.rs:185`, `screened.rs:121,154`).
- **A user cannot store their own workflow composite.** Table and repository exist; nothing anywhere calls them. Ours ship as files; theirs has storage nobody can reach.
- **The generated tool documentation is only ever produced inside tests.**
- **The concept judge is a direct HTTP chat call**, not a spawned agent — the only remaining one in the product.
- **Nothing in production ever marks a node for review after a retraction.** Both places that set the flag are inside test modules.
- **The handoff's foundation numbers are wrong in all three.** It says 41 tests / 26 red / 15 green (`docs/HANDOFF.md:47`). The files say **43 / 25 / 18**.

### Corrections owed to the red-test list itself

- Four entries describe an assertion the test never reaches. Two die because ingest refuses a dirty tree; two die because a path cannot be resolved. Their stated reasons describe a world that no longer exists.
- Two entries claim "no facet column". The column exists.
- Two entries say "pending your ruling". You ruled both — the container level rule on 2026-09-19, and the branch question earlier. The stale wording is also inside the test file.

---

## 3. THE GAPS

### MISSING — no code at all

| Gap | Size | Blocks |
|---|---|---|
| "Calls" edges from the language server, five languages | Large. One serial chain inside ingest. | 20 of the 25 red tests. Levels, enrichment quality, staleness, the whole graph's meaning. |
| A node above the file (package, module, crate) and the artifact node itself | Large. Same chain. | Levels, container summaries, "which repo is this". |
| Summaries are never embedded when submitted | Medium. One write path. | Vector search means nothing until this lands. |
| Anything that starts enrichment | Small. One command, one button. | Every summary in the product is empty. |
| Vector search in the product | Small. The tool has it; the app's contract has no mode field. | Our one clear advantage is invisible to a user. |
| A way for a person to start a workflow | Medium. | Nothing agentic can be started from the app. |
| An agent-route screen, and a "connect your agent" screen | Medium. | Without both, no agent can reach Hylla's tools at all. |
| First-run / onboarding | Medium. Zero files today. | A new user sees a terminal and no clue. |
| Ingest progress | Small. Ingest is deliberately synchronous today. | On a real repo the UI is dead for minutes. |
| Concept surfaces | Medium. Currently hardcoded off. | Concepts are invisible product-wide. |
| Editing on a copy instead of live state | Large. The ruled design; the current code edits live. | Safety of the whole editing story. |
| Splitting oversize content into numbered nodes | Medium. Currently hard-fails. | Any file too big for the embedding model. |
| Real community detection | Large. | The named gate for retiring graphify. |
| Cross-harness settings translation | Large. | Half of the declared isolation story. |
| Accessibility checks beyond one screen | Medium. One spec scans one route. | Kanban, settings, terminal, mobile all unchecked. |
| The fresh-install acceptance gate | Medium. A deletion manifest exists; no executable gate does. | Proving a clean machine works. |
| A workflow step that runs a plain command, not an agent | Small once you rule the shape. | Cleanup steps inside workflows. |

### BUILT BUT UNREACHABLE

- **The kanban has no desktop route.** Not in the command palette, not in the sidebar. The only entry is the phone drawer.
- **Workflow list/upsert, prompt groups and agent routes** have a desktop command and an HTTP route each. No screen calls any of them.
- **12 admin tools** are routed and documented and always fail.
- **Two graph buttons are physically covered** by the artifact picker — "Refine layout" and "Collapse selected subtree". Proven by asking the browser what is at each button's centre.
- **The PDF limits declaration path**, complete and tested, with no caller.
- **User-stored composites** — table, repository, four methods, zero callers.
- **The generated tool docs renderer** — four callers, all tests.
- **Two audit readers** for run and tool-call lifecycles — every caller is a test, while the write half runs live.
- **The benchmark crate** has no dependent. It works if you know it exists. Nothing points at it.
- **A second, dead way to write the language-server registry** (`lsp_declare`) with no callers at all.

### BUILT BUT UNUSABLE

- **Search results.** 18 of 20 rows render byte-identically. The path — the only thing that tells them apart — is in the markup and never shown. Roughly three quarters of what search ranks over is bookkeeping, not code.
- **Node detail.** Four facts, zero edges, no source, no link to the file, no action.
- **The graph picture.** One colour, one size, no labels. You cannot tell a function from an import.
- **Ingest results never appear.** The backend has the new artifact immediately; the list does not refresh. Only a reload shows it.
- **The command line cannot run a workflow in practice** — six required arguments, including a separately minted capability and a raw number seed.
- **Ingest cannot be run twice** on the same repository.
- **A fresh install cannot run the one shipped workflow.** No agent routes are seeded, and all three harness profiles have a null MCP seed (`crates/hylla-settings/src/harness.rs:748,764,780`), which the runtime refuses rather than faking.

---

## 4. THE CRITICAL PATH

### One serial chain — same files, one at a time

1. **Stop ingest dirtying the repository it reads.** Independent, small, and it unblocks two red tests today.
2. **Build "calls" edges from the language server.**
3. **Delete static cross-file resolution** once the real edges exist.
4. **Mint container nodes and the artifact node; stop minting file nodes.**

Twenty of the twenty-five red tests hang off steps 2–4. Nothing downstream can run beside them, because step 4 changes what nodes exist.

### Then, all at the same time

- Levels become dependency depth, not nesting depth.
- Enrichment shows a caller what the thing it calls does.
- A change re-summarises everything above it.

### Then, at the same time

- Embed summaries when they are submitted.
- Containers embed their summary only.

### Starting now, beside all of the above

- Fix the editing path that breaks on artifact-relative ids.
- Fix non-code file rebuild and duplicate content storage.
- Agent-route screen, MCP-seed screen, workflow start button.
- Enrichment trigger.
- Vector search in the app's contract.
- A desktop route to the kanban.
- Move the two graph buttons out from under the picker.
- Show the path in search results; hide bookkeeping nodes from search.
- First-run screen.
- Wire or delete every dead surface in §5.

---

## 5. WHAT SHOULD BE DELETED, NOT FINISHED

Delete outright:

- `lsp_declare` and its singular reader — a second way to write the same table is a rival source of truth, not a feature.
- `app/src/modules/terminal/TypingLockBar.tsx` — the whole file is `export {};`.
- `app/src/mobile/keys.ts` — a five-line re-export nobody imports.
- `hylla-doc`'s own default PDF limits — delete it so the compiled fallback cannot be reached, and leave one place those limits come from.
- Two unused list readers (`granularity_list`, `skills_list`) unless a listing screen is planned.

Move, don't keep in production:

- `nodes_of` in the work store — seven callers, all tests, and a second unpinned way to read the work database is what drifts.

Decide, then wire or delete (each is cheap to wire, and each currently reads as done):

- User-stored composites.
- The generated tool docs renderer.
- The two audit lifecycle readers.
- The admin harness stubs.

---

## 6. RULINGS OWED

**R1 — Ingest writes into the repository it reads.**
The language server creates `Cargo.lock`; the next ingest refuses the tree as dirty.
Options: (a) always ingest a clean copy; (b) ignore paths the language server creates; (c) only refuse on changes to tracked files.
**Recommend (a).** It is the same copy idea already ruled for editing, and it keeps the dirty check honest instead of teaching it exceptions.

**R2 — What does a container embed when there are no summaries?**
Two rulings disagree. One says its own content. One says only a summary.
Options: (a) only a summary, so a container with no summary embeds nothing and says so; (b) its own content.
**Recommend (a).** It keeps one rule for containers in every mode.

**R3 — Is an LLM pairwise verdict "generation"?**
If yes, the concept judge must run as a spawned agent and the direct chat call goes.
Options: (a) yes — convert it; (b) no — declare it a named exception.
**Recommend (a).** It is the last chat-model call in the product, and an undeclared exception is exactly what the rule forbids.

**R4 — Can a user store their own workflow composite at MVP?**
Options: (a) wire the existing table, user's own winning over ours by name; (b) delete the table and say plainly that composites ship as files only.
**Recommend (a).** Ours ship as definitions; the rule says a user's must work the same way.

**R5 — Should the search page size be declarable?**
Today the adapter has a compiled default of 20. It is reported and resumable, so it is not a hidden cap — but a user cannot change it.
Options: (a) make it declarable; (b) leave it and record why.
**Recommend (a).** It is a one-line settings read.

**R6 — Does the app's HTTP surface owe time travel at MVP?**
Today it cannot express a point in time at all. It rejects the attempt loudly, which is safe but accidental.
Options: (a) add it now; (b) schedule it after the loop closes.
**Recommend (b).** It is a viewer gap, not a correctness hole.

**R7 — Is the benchmark crate meant to be operator-only?**
It works but nothing points at it.
**Recommend: operator-only is fine** — say so in one line so nobody rediscovers it as a gap.

**R8 — The 12 admin stubs: scheduled or abandoned?**
Their comments name a later unit; that is a schedule, not a fact in the code.
Options: (a) finish them — the storage they need mostly exists; (b) remove them from the advertised tool list until they work.
**Recommend (b) now, (a) later.** An agent seeing an internal error is worse than not seeing the tool.

---

## 7. WHERE THIS SCOREBOARD IS UNCERTAIN

**The foundation run was not against the live tree.** The live tree does not compile — another workflow is mid-edit in the settings crate. The run used a scratch copy restored to this commit's bytes. Valid, but it is a copy.

**One declared language server was missing** from the machine. The declared fallback was used, so the run stands, but not on the preferred tool.

**The walkthrough of the app was in a browser, not in the desktop shell.** The main window and settings window white-screen outside the desktop shell — expected, not a defect — so the graph was judged in its standalone form, not as an in-app tab.

**Nothing was built or run for:** the desktop shell, the phone build, the command-line binary, or the concept engine. Claims about four crates that were mid-edit tonight are reads of the bytes only, not executed.

**No accessibility numbers are given.** The contrast probe was wrong and produced garbage. One screen is scanned automatically; nothing else is. Treat contrast as unknown, not as fine.

**Not checked at all:** the skills we ship into an agent's working directory, prompt coverage per node type, the fresh-install acceptance gate, cross-artifact concept correctness, and the whole mobile build.

**Every "missing" line is an absence claim over the paths that were searched**, not a proof over the whole tree. Where a search found nothing, that is stated as nothing found.

**26 cargo processes were running during the app walkthrough.** The devserver waited on the lock, then built and ran clean, so the crates it links do compile at this commit.

**One thing in this document is measured, not inferred, and worth repeating:** ingest's own tooling dirties the repository it is reading. It has no test of its own anywhere. It is currently blamed on a different unit.
