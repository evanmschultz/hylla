# PLANNING — the whole of Hylla: board, projects, terminal, applets

Draft for the developer's answers · **not a ruling**.
Code claims need verification against the current checkout; they are not shipped-state evidence.

## How to use this file

1. Read [The whole picture](#whole-picture), then [The 4/4](#four-four). Two screens.
2. The [Map](#map) lists every decision, one row each. Tap an id to jump to it.
3. Each decision: question · ruled · code today · options · debaters · **Rec** · what would change it · card.
4. **Rec** is a recommendation. **Needs you** = a call only you make (DL-348 item 11). **not proven** = nobody ran it.
5. Then [Build order](#build-order) and [Already decided](#already-decided). Answer at the bottom, in [YOUR ANSWERS](#your-answers). "ok" accepts the Rec.
6. Follows **DL-467** and **DL-469**: BLOCKED BY = a WAIT between board items ("cannot happen until X is done"), never a dependency; DEPENDS ON = real reliance on a real thing; audit = a log. The three designs were written before them; where they clash, the DL wins and the section says so.
7. **Shapes:** under a decision = the decisions whose answer depends on this one. This one is up; they are down (DL-468 item 4). Mostly the Map's "Answer first" column, turned around.
8. **→ changes X** after an option = picking that option would change decision X.
9. **Style (ruled, DL-623 item 3, DL-672):** about 80% ASD-STE100 (Simplified Technical English). Short sentences, one idea each, common words, active voice and plain verbs; no claim of formal compliance.
   - Sources: [OpenRouter Claude Code Guide](.hylla/attachments/OpenRouter%20Claude%20Code%20Guide.md) and [OrcaRouter Security and Privacy Guide](.hylla/attachments/OrcaRouter%20Security%20and%20Privacy%20Guide.md), quoted in DL-672.
   - It applies to contributors, Hylla's default ingestion prompts, contributor workflow prompts and our docs.
   - Users may change or remove it in their own prompts.
   - Hylla never overrides a user's CLAUDE.md, AGENTS.md or agent files.

**Walkthrough priority:** start with what unblocks the local graph, stock SQLite and GDD. The board owns execution order; this is not another work list. Hosted-service choices must not hold up local MVP work. Before detailed team design, discuss the hosted corpus database and schema portability in [S9](#s9). Discuss receipts with [B20](#b20).

**Sources**
- DL-n = [decisions log](docs/MVP_DECISIONS_LOG.md): resolve by number, newest wins.
- Card ids = the first 8 characters on the board, or the full key where a card has a named key.
- **Outside ids** (not this file's): **board Q8-Q36** = question cards on the board · **Tillsyn D1-D9** = sections of the comparison [C] · **clash C1-C8** = §4 of hylla-rulings.
- **Evidence links open on the Mac only**: `.hylla/*` is gitignored (the `/.hylla/*` rule in `.gitignore`). Load-bearing lines are quoted inline.
- Card quotes and implementation claims need re-checking before use as evidence. This file is a plan, not a live verification record.

**Debaters** (designs and critiques given to the first writer; no file saved): **Foundation** (fewest fixed rules), **Path** (shortest road to daily use), **Person** (you, on Mac and phone). Lines give their position after critique.

**Research**
- [whole-graph-model](.hylla/evidence/2026-10-02-planning/whole-graph-model.md)
- [whole-projects-levels](.hylla/evidence/2026-10-02-planning/whole-projects-levels.md)
- [whole-board-audit](.hylla/evidence/2026-10-02-planning/whole-board-audit.md)
- [whole-terminal](.hylla/evidence/2026-10-02-planning/whole-terminal.md)
- [whole-applets-sharing](.hylla/evidence/2026-10-02-planning/whole-applets-sharing.md)
- [whole-code-quality](.hylla/evidence/2026-10-02-planning/whole-code-quality.md)
- [whole-waiting](.hylla/evidence/2026-10-02-planning/whole-waiting.md)
- **[C]** Tillsyn [comparison](.hylla/evidence/2026-10-02-tillsyn-refresher/comparison.md) (Tillsyn D1-D9)
- **[R]** Tillsyn [refresher](.hylla/evidence/2026-10-02-tillsyn-refresher/refresher.md)
- [hylla-rulings](.hylla/evidence/2026-10-02-tillsyn-refresher/hylla-rulings.md) (clash C1-C8 = its §4)
- **[BD]** [research-board](.hylla/evidence/2026-10-02-planning/research-board.md)
- **[PL]** [research-projects-levels](.hylla/evidence/2026-10-02-planning/research-projects-levels.md)

---

<a id="whole-picture"></a>
## The whole picture

When Hylla works right and is done. Ruled lines cite a DL. **Open** lines link the decision that settles them.

- **In short:** What is asked: context: the finish line, what Hylla looks like when done; read first, then the 4/4.
  - This section is NOT a choice. It is the finish line: what Hylla looks like when it works and is done.
  - Read it first. Then read the 4/4, which is the first step of the work.
  - In the flow, this box links straight to the end. That link means 'this is where we are heading'. It is not a second route.
  - Each line is one of three kinds:
    - ruled: you already decided it (a DL number is given);
    - open: a decision further down settles it (its id is linked, e.g. B1);
    - open, needs you: only you can settle it.
  - Tiny example of the whole thing: a card 'Board per project' waits on the card 'Move to stock SQLite'. It relies on the function reach() in the code. Its agent's work is written to the audit log. All three are graphs you can walk between.
  - Why it matters: every decision below is judged by whether it gets us here.
  - If left alone: nothing breaks. It is a picture, not a task.
- **Words used:**
  - *graph*: Things (nodes) joined by labelled links (edges). Like a mind map you can walk.
  - *node*: One thing in a graph: a card, a function, a file, a run.
  - *edge*: A labelled link between two nodes, e.g. 'card A is blocked by card B'.
  - *store / database*: One file on disk that holds data. Hylla has several.
  - *DL-n*: A numbered ruling of yours in the decisions log. When two disagree, the newer (higher) number wins.
  - *Open*: Not decided yet. The linked decision id is where you decide it.
- **Why:** Context only, nothing to pick. The writers put it first so every later choice can be checked against one shared goal. Your own words placed it there: 'the only other option from WHOLE PICTURE is to the end... so it isn't a choice at the start... we do the 4/4'.
- **Your answer so far:** No choice recorded. None is needed: this is context.

1. **One settings store, rows only.** `settings.db` is not a graph (DL-466 item 1).
   - **Open:** it also holds projects, people, agents and the list of store files. See [P1](#p1) (amends DL-294), [I1](#i1), [F2](#f2).
   - **In short:** What is asked: context, nothing to decide: settings is rows, not a graph.
     - What it says: settings live in one file, settings.db. It is a plain table store, NOT a graph.
     - That is ruled (DL-466 item 1: 'Every Hylla database except settings.db is a graph').
     - Example: your harness setups, your workflows, the folders you trust. Each is kept as rows in a table, like a spreadsheet.
     - What is still open: the plan also wants settings.db to hold the list of projects, people, agents, and which file holds which board.
       - where a project's record lives: P1 (it would amend DL-294);
       - people and agents: I1;
       - the list of store files: F2.
     - Why it matters: settings is the one place every other file is found from.
     - Today: a project is a terax 'space': one untyped JSON row in settings.db. No Rust code reads it as typed data.
   - **Words used:**
     - *settings.db*: The one file for settings and setup. It is tables of rows, not a graph.
     - *row*: One line in a table, like one line in a spreadsheet.
     - *space (terax)*: Today's project record, inherited from terax, the app Hylla's desktop is built from.
     - *untyped*: Stored as loose text; the code does not know its fields, so it cannot check them.
     - *DL-294*: Your ruling that Hylla is a terminal built on terax: reuse terax, and never keep a second copy of a fact terax or the trusted-folders list already holds.
   - **Why:** Context: the 'settings is not a graph' half is ruled. The writers want projects, people and agents there because those facts cross every project. One project's file cannot hold the list of all projects.
2. **Every other store is a graph** on the one storage port (DL-466 item 1, DL-336 item 1):
   - the corpus: code, docs, papers, libraries. **Answered 2026-10-30 ([U2](#u2)):** users choose database shards and separate stores; content links across stores without copying;
   - a board for each project (DL-466 item 4), plus the system board (DL-450 item 4). **Open:** each board in its own file ([B1](#b1); would supersede DL-348 item 18);
   - one audit log per project (DL-301), plus the system log (DL-450 item 4).
   - **In short:** What is asked: context, nothing to decide: every other store is a graph.
     - What it says: every other file is a graph, and all of them use the same storage code.
     - That is ruled (DL-466 item 1; DL-336 item 1: 'SAME storage, SAME traversal, SAME viewer').
     - The graph files:
       - the corpus: what Hylla has read in (code, docs, papers, libraries);
       - a board per project (DL-466 item 4), plus one system board (DL-450 item 4);
       - an audit log per project (DL-301), plus one system log (DL-450 item 4).
     - Example: project 'bage' gets its own board graph and its own audit graph.
     - Today it is not so:
       - all cards sit in one shared file, work.db;
       - there is one audit.db, and its code says it is 'deliberately' NOT on the shared storage code.
     - Open, or newly answered:
       - the corpus: answered 2026-10-30. Users choose shards and separate stores; links cross stores without copying (U2);
       - each board in its own file? (B1; would replace DL-348 item 18, which made one shared work.db the default).
   - **Words used:**
     - *corpus*: Everything Hylla has ingested: code, docs, papers, libraries, as one big graph.
     - *ingest*: Hylla reading a folder of code or docs and turning it into a graph.
     - *board*: The kanban board: cards in columns. In Hylla each card is a node in a graph.
     - *system board / system log*: The board and log of the one system agent that may hold wider access, only with your yes (DL-450).
     - *audit log*: The record of what each agent ran: tools, model, harness. A log, not a judge.
     - *storage port*: The one piece of code every graph file is read and written through. Same rules for every graph.
     - *work.db*: Today's single file holding every card for every project.
   - **Why:** Context. You ruled it so every graph can be walked, searched and shown the same way. One walker, one viewer, one set of rules, instead of a different tool per file.
3. **Stores connect by edges** (DL-466 item 1). **Proposed:** an edge to a small local anchor that holds the far address ([F1](#f1)).
   - **In short:** What is asked: context, nothing to decide: stores join by edges.
     - What it says: the graph files connect to each other by edges.
     - That is ruled (DL-466 item 1: 'Their nodes connect across databases by edges').
     - Example: a card on the Hylla board points at the function reach() in Hylla's code, which lives in the corpus file.
     - The snag: the database engine cannot link a row in one file to a row in another file.
     - Today: a card holds the code's address inside the card's own content ('refs'), not as an edge.
     - Proposed (F1): put a small stand-in node, an 'anchor', in the card's own file. It holds the far address. The real edge points at the anchor.
     - You decide in F1 whether that counts as 'connecting by edges'.
   - **Words used:**
     - *anchor*: A small stand-in node in the same file. It holds the address of the far thing, and nothing else.
     - *address*: How Hylla names a thing so it can find it again, e.g. bage@main/src/lib.rs/function.
     - *refs*: Today's code addresses written inside a card's content, not as edges.
   - **Why:** Context. The ruled part is the goal. The anchor is only F1's proposal. The writers prefer it because today's graph reader (neighbourhood) silently skips any edge whose far end it cannot find, and an anchor is always in the same file.
4. **A board item's links** (DL-466 items 3 and 5, as corrected by DL-467):
   - BLOCKED BY another board item: a WAIT, "this cannot happen until X is done", not a dependency. It may cross boards and lanes, and may wait on capacity (until a named group of items finishes). Most waits can be shifted, by a person or by code (DL-469 item 1, refining DL-467 item 1);
   - DEPENDS ON a real, existing thing: a node in a graph (for code, ideally a function or block, also from a library), a file, or a resource (DL-467 item 2). Its name may change ([B5](#b5), [Naming](#naming));
   - the two never overlap in meaning (DL-467 item 3);
   - planning items point at the files they plan to create or change; done items point at what was made (DL-466 item 5; its audit sentence is replaced by DL-467 item 4). **Open:** how these sit beside DEPENDS ON ([B6](#b6), Q1). Picker links are separately ruled: structured `links` plus `refers_to` edges, never parsed from text; card edits update edges atomically (DL-644/650/655);
   - plans and made links go to files first, and to graph nodes after dogfood (DL-466 item 5). That timing is not ruled for DEPENDS ON ([B4](#b4)).
   - **In short:** What is asked: context, nothing to decide: a card's two links.
     - What it says: a card has two kinds of links, and they never mean the same thing (DL-467 item 3).
     - BLOCKED BY = a wait: 'this cannot happen until X is done' (DL-469 item 1).
       - It only joins card to card.
       - It may cross boards and lanes.
       - It may wait on capacity: until a named group of cards finishes, so the machine is free.
       - Most waits can be shifted, by a person or by code.
       - Example: 'Board per project' waits on 'Move to stock SQLite'.
     - DEPENDS ON = real reliance on a thing that exists now (DL-467 item 2).
       - It points outside the board: a code node (ideally a function), a file, or a resource such as a set of papers.
       - Example: a card relies on the function reach() in card.rs.
       - Its name may change (B5, Naming).
     - Also ruled: planning cards point at files they will change; done cards point at what was made (DL-466 item 5).
       - These go to files first, and to graph nodes after dogfood.
     - Open: how plans and made links sit beside DEPENDS ON (B6), and when DEPENDS ON may point at code nodes (B4).
     - Today: there is no BLOCKED BY link in the code at all.
   - **Words used:**
     - *lane*: A separate working copy of the code on its own git branch, where one piece of work is built.
     - *capacity wait*: Waiting until enough other work is done that the machine is free, not because of a real need.
     - *resource*: Something else ingested that a project can use: another database, papers, research.
     - *dogfood*: Using Hylla to build Hylla itself, for real.
     - *plans / made links*: 'This card will change these files' and 'this card produced these files'.
   - **Why:** Context, all ruled except B4, B5 and B6. You split the two links because in Tillsyn one link could mean both, 'two types of edges doing the same thing'.
5. **A board belongs to a project** and links to that project's artifacts, and to other ingested databases as resources (DL-466 item 4). **Open:** how resources are stored ([P5](#p5)).
   - **In short:** What is asked: context, nothing to decide: a board belongs to a project.
     - What it says: each board belongs to one project (DL-466 item 4).
     - It links to that project's artifacts. It may also link to other ingested databases as 'resources'.
     - Example: the Hylla project's board links to the Hylla code artifact, and to a papers database as a resource.
     - Open: where the list of a project's resources is kept (P5). The Rec there: a list on the project record, which cards point at.
   - **Words used:**
     - *project*: A repo, a folder, an artifact, or what you define (DL-419 item 1). It owns one board.
     - *artifact*: One thing Hylla has ingested, on one git branch, e.g. the bage code on main.
     - *resource*: Another ingested database a project uses, e.g. a set of papers.
   - **Why:** Context. The ownership is ruled. Only the storage of the resource list is open.
6. **Board embeddings are OFF by default** (DL-531 item 6, newer than DL-466 item 2's default). The first-run tutorial offers them, with an explanation. **Ruled (DL-623 item 4):** a failed embed fails loudly when it happens; a search then falls back to keyword plus what did embed, and warns ([B14](#b14)).
   - **In short:** What is asked: context, nothing to decide.
     - Off by default. The tutorial explains them and offers to turn them on (DL-531 item 6).
     - While off, the MCP and the app offer keyword search only (DL-531 item 6).
     - Board enrichment is embeddings only for now; full graph enrichment waits for the board graph (DL-531 item 7).
     - Example, once on: searching 'slow login' finds a card titled 'auth takes 4 seconds', with no shared word.
     - Also ruled: while on, a failed embedding fails loudly and stops (HYLLA §1).
     - Ruled (DL-623 item 4): a failed embed fails loudly; a search falls back and warns ([B14](#b14)). Ruled (DL-625 item 4): your override may publish a limited ingest, declared and loud; it amends DL-161.
   - **Words used:**
     - *embedding*: A list of numbers that captures what a text means, so similar meanings can be found.
     - *search by meaning*: Finding text that means the same thing even when the words differ.
   - **Why:** Context. You first wanted them on by default (DL-466 item 2); DL-531 item 6 changed that to an opt-in.
7. **Audit is a trail**: a structured record, easier to search than logs, of what ran, which tools, model and harness. It judges nothing; your workflows read it (DL-467 item 4). **Open:** how it is searched ([U7](#u7)).
   - **In short:** What is asked: context, nothing to decide: audit is a trail.
     - What it says: audit is a trail, a record of what happened. It is not an agent and judges nothing (DL-467 item 4).
     - It holds what ran, which tools, which model, which harness.
     - It is more structured than normal logs, so it is easier to search.
     - You and your agents read it in your own workflows to see what went well and what went wrong.
     - Example: 'which runs on the bage project used tool X and failed last week?'
     - Open: how a workflow searches it (U7). Today the MCP tools can only look up by an exact run, agent or workflow id.
   - **Words used:**
     - *harness*: The agent program Hylla launches, e.g. Claude Code.
     - *workflow*: A set of agent steps you declare, which Hylla runs and checks.
     - *MCP*: The standard way an agent calls Hylla's tools.
   - **Why:** Context, ruled. You chose a plain record so judgement stays in workflows you write, not built into Hylla.
8. **Authority, retained data and the phone/iPad link (DL-635; card 7e976624):**
   - The desktop remains the development host and source of truth. Retaining data on another device does not give it independent development authority.
   - Default: retain all project data locally, including loaded board threads, across connections, subject to the user's exclusions and file opt-ins. Initial transfer may stream; reconnect exchanges only changes since the last connection, not a wiped and rebuilt copy.
   - Users choose retention per device, project, column/archive and applet. Lazy/on-demand loading is an option, not the default. Photos, attachments and files sync only by explicit choice.
   - Setup explains the choices. Accepting defaults requires a separate, clear acceptance of the storage cost. Disconnected views show that they may be old.
   - Live terminal, card and comment typing must cross devices. Reject stale card edits with “changed on the other device”, keeping the user's text.
   - Offline board drafts and Send both work. Send queues locally, transmits automatically when the link returns, then confirms through push. Delivery/read notices for other remote devices belong in the receipts discussion, not an assumed notification scheme.
   - Retained phone data is readable only after the phone lock opens. Offline applets retain their packaged runtime assets and own data; they are not the only offline use.
   - Sync while the app is open is the default. Background sync is an opt-in user setting where the platform permits it. Packet sizes, transfer bounds and iOS background behaviour need measurement; JSON alone proves none of them. Oversized replies are split, never refused.
   - Broad retention does not settle raw corpus-database or development-source replication, or offline development edits. [A2](#a2) and [S2](#s2) keep these scope and authority questions explicit; no database-cloning mechanism is selected.
   - Remote development may use a host the user rents, owns and controls, such as a VM running Hylla and the repo. Hylla Inc never provisions execution servers for users. [S9](#s9) carries this MVP-or-later decision for the full planning session (DL-671 item 2), separate from relay and hosted-corpus services. A prerelease checklist item must bring it back before release; no current work waits on it.
   - Compatibility concerns Hylla phone/host protocol versions, not OS versions. DL-635 rules a named pre-MVP mismatch refusal that identifies which device to update. At MVP each side also accepts the previous protocol version. Implementation and proof remain owed.
   - These requirements govern the device, board and applet choices below; they replace a light-cache/lazy default and an absolute ban on background sync.
9. **What you see:**
   - the board's own graph view, linking each board item to the real nodes it depends on in other graphs (DL-466 item 6, DL-467 item 5);
   - from any card, one step into the real code, on desktop, phone and MCP (DL-467 item 5);
   - from a decision card, the chain of work, files and nodes it touches, with totals (DL-466 item 7);
   - later, where logic is repeated, as cards on the board ([Q4](#q4)).
   - **In short:** What is asked: context, nothing to decide: what you see.
     - What it says: what you will see when it is done.
     - 1. The board's own graph view. It links each card to the real code, files and papers it relies on (DL-466 item 6, DL-467 item 5).
     - 2. From any card, one step into the real code: on desktop, phone and MCP (DL-467 item 5).
       - Example: tap a card's link and the editor opens reach() in card.rs.
     - 3. From a decision card, the whole chain of work, files and code it touches, with totals (DL-466 item 7).
     - 4. Later: duplicated code shown as cards on the board (Q4). The source is the code review: 183 entries over 16 passes, with repeats not yet removed.
     - Today (found by keyword search, not proven): no board on the graph page, and nothing opens a node in the editor.
   - **Words used:**
     - *graph view*: A screen that draws the graph as dots and lines you can move around.
     - *decision chain*: Everything that hangs off one decision: the cards, files and code it leads to.
     - *one step*: One tap or one tool call, not a search or several hops.
   - **Why:** Context. Items 1-3 are ruled; your words: 'Seeing the whole and how it connects is the point.' Item 4 is the Q4 Rec, not ruled.

```
 settings.db   rows (open: projects, people,
               agents, the store list)
       | names every file below
       v
 board:<project>           audit:<project>
  card -blocked by-> card    run ··· tool-call rows
  card -blocked by-> [A] -> card in another board
  card -depends on*-> [A]    run -> [A] (pinned)
                       |             |
                       v             v
 corpus: code · docs · papers · libraries
  file -> function -calls-> function
 [A] = anchor holding a far address
 -blocked by-> = a wait, never a dependency
 * name open, see B5 and Naming
```

**Shapes:** [P1](#p1), [I1](#i1), [F2](#f2), [U2](#u2), [B1](#b1), [F1](#f1), [B5](#b5), [Naming](#naming), [B6](#b6), [B4](#b4), [P5](#p5), [B14](#b14), [U7](#u7), [Q4](#q4)

---

<a id="four-four"></a>
## The 4/4: the fixed rules everything builds on

4/4 = the few things that must just work underneath. Hylla's own and fixed: "graph construction, the APIs, and how declarations are ENFORCED" (DL-402 item 2).

- **In short:** What is asked: context: the fixed base everything builds on. It answers 'is 4/4 the simple route?' with no: it is the base under every route.
  - Your question: 'is this the simple route we build and limit to 4/4, and the other path is the complex option?'
  - Short answer: no. The 4/4 is not one of two routes.
  - It is the base EVERY route stands on: the few things that must just work underneath.
  - The name is your metaphor: like a song in 4/4, a steady beat that others build on.
  - Everything flexible (columns, card kinds, colours, workflows) sits on top and is yours to declare.
  - The 4/4 is the FIRST step of the work. The whole picture is the finish line, which is why it links to the end.
  - The list has three parts:
    - Ruled (11): you already decided these. Nothing to answer here.
    - Proposed (6 items, 7 decisions): the writers' ideas. Each is answered in its own decision, not here: F2, F1, F5, L1, B12, and item 5 holds two (B14 and Q2). Since then B14 is ruled (DL-623 item 4).
    - Declared by users: things you set in settings, any time.
  - Why it matters: if these slip, everything above them breaks in many places at once.
  - Note: picking these items is the writers' grouping, not a ruling.
- **Words used:**
  - *4/4*: Your phrase for the fixed base that must 'just work, so people can build on top of it'.
  - *Hylla's own and fixed*: What you ruled Hylla decides: 'graph construction, the APIs, and how declarations are ENFORCED' (DL-402 item 2).
  - *declared*: Set by you as data in settings, never built into the code.
  - *proposed*: A writer's idea that needs your yes, in the decision it links to.
- **Why:** Context, not a choice. DL-402 already splits the world in two: users declare prompts, workflows and taxonomies; Hylla owns graph building, the APIs and enforcement. The 4/4 lists the Hylla-owned half that the board and projects push needs. Your words: 'we do the 4/4' first.
- **Your answer so far:** No choice recorded, and none is needed. Your 00:57 note ('simple route vs complex?') is answered in the first lines: the 4/4 is the base under every option, not the simple option.
- **Missing to decide:** your 01:23 note says 'see my comment in chat'. That chat comment is in no file, so nobody writing this could read it.
  - Please paste that chat comment into the comment field under this box.
  - Nothing else waits on it. No other decision and no build step needs it first.
  - Once it is pasted, this box is checked against it and redone if needed.

**Ruled**
1. Every store but settings is a graph on one storage port — DL-466 item 1, DL-336 item 1.
   - **In short:** What is asked: context, ruled: every store except settings is a graph on one storage code.
     - Ruled: every file except settings is a graph, and all use one storage code (DL-466 item 1, DL-336 item 1).
     - Example: the corpus, the bage board and the bage audit log are all read and written the same way.
     - Why it is in the 4/4: if each file had its own storage code, the walker, the search and the graph view would each need a copy per file.
     - Today: the audit log is not on it (its code says so on purpose). Changing that is U1.
   - **Words used:**
     - *storage code / port*: The one piece of code all graphs go through to be read and written.
2. BLOCKED BY joins board items only, and gates every forward move — DL-467 item 1, DL-424 item 2. It is a WAIT ("cannot happen until X is done"), not a dependency: it may cross boards and lanes, may wait on capacity, can mostly be shifted, and never sets a level — DL-469 items 1-2.
   - **In short:** What is asked: context, ruled: BLOCKED BY is a wait between cards and gates every move.
     - Ruled: BLOCKED BY joins cards only. It is a wait: 'cannot happen until X is done'.
     - A blocked card cannot move forward at all, not even into 'in progress'. Hylla refuses and names the blocker (DL-424 item 2).
     - Example: drag 'Board per project' to 'In progress' while 'Move to stock SQLite' is open: refused, 'blocked by Move to stock SQLite'.
     - It may cross boards and lanes, may wait on capacity, and can mostly be shifted (DL-469 item 1).
     - It never sets where a card sits in the graph view (DL-469 item 2).
     - Today: none of this exists. There is no BLOCKED BY link in the code.
   - **Words used:**
     - *gate a move*: Hylla refuses to move the card to the next column.
     - *level (in a graph view)*: How high or low a node is drawn. A wait never decides it.
   - **Why:** Ruled. Not a choice. The open details (loops, waits on another board) are in B3.
3. DEPENDS ON joins a board item to a real, existing thing outside the board only — DL-467 item 2.
   - **In short:** What is asked: context, ruled: DEPENDS ON joins a card to a real thing outside the board.
     - Ruled: DEPENDS ON joins a card to a real thing that exists, outside the board only (DL-467 item 2).
     - Real things: a code node (ideally a function or block, also from a library), a file, or a resource such as papers.
     - Example: the card 'Levels' relies on the function reach() in crates/hylla-mcp/src/tools/card.rs.
     - It never points at another card. That is BLOCKED BY's job.
     - Its name may change to make the difference plain (B5, Naming).
   - **Words used:**
     - *code node*: One piece of code in the graph, like one function.
4. The two never overlap in meaning — DL-467 item 3.
   - **In short:** What is asked: context, ruled: the two links never overlap.
     - Ruled: the two links never overlap in meaning (DL-467 item 3).
     - BLOCKED BY = wait on a card. DEPENDS ON = rely on a real thing outside the board.
     - Why: in Tillsyn, one link could mean both, and you named that a mistake: 'two types of edges doing the same thing'.
   - **Words used:**
     - *Tillsyn*: Your earlier board project. Hylla treats it as research and lessons (DL-209). One ruling points at it directly: levels work 'the way Tillsyn did it' (DL-438 item 1).
5. Every board query is scoped: database, artifact, version, snapshot, git hash — DL-423 item 6.
   - **In short:** What is asked: context, ruled: every board read is fenced to one scope.
     - Ruled: every board search or read is fenced to one scope (DL-423 item 6).
     - The fence can be: which file, which artifact, which version, which snapshot, which git commit.
     - It never returns another project's or another branch's cards.
     - Example: searching the bage board for 'login' never shows a Hylla card.
     - Today, in plain words: four of the agent tools that read cards do not check the fence. Nothing leaks yet, because there is only one board. Once each project has its own board (B1), those four reads could show another project's cards. Fixing them is L3.
   - **Words used:**
     - *artifact*: one thing Hylla has read in, on one git branch, e.g. the bage code on main.
     - *MCP*: the standard way an agent calls Hylla's tools.
     - *work.db*: today's one file that holds every card for every project.
     - *scope*: The fence around what one search or read may return.
     - *snapshot*: A numbered ingest: the 5th time Hylla read this artifact.
     - *version*: A release, e.g. 1.2.0, or a place in git history.
     - *git hash*: The id of one git commit.
   - **Why:** Ruled. Not a choice. Where the fence is enforced is L3.
6. Reach is your own level and below — DL-438 item 1.
   - **In short:** What is asked: context, ruled: reach is your own level and below.
     - Ruled: an orchestrator reads and writes cards at its own level and below, and no others (DL-438 item 1).
     - Enforced by lagom.
     - Example: an orchestrator on branch work/ka sees work/ka's cards, not main's and not work/kb's.
     - What a 'level' is, is NOT ruled yet. That is L1.
     - Today: the code has one flat board. The orchestrator reaches every card. The code says 'levels are not yet designed'.
   - **Words used:**
     - *orchestrator*: The agent that plans and hands out work for one level, e.g. one per git branch.
     - *level*: A step in the project tree: project, sub-project, branch, card. Exact steps are L1.
     - *reach*: Which cards an agent may read and write.
     - *lagom*: Hylla's own tool that fixes what each agent is allowed to do, so the agent cannot widen it.
   - **Why:** Ruled. Not a choice. You ruled it because an orchestrator writing any card on the board was wrong: 'Only their level and below!!!'
   - **Your answer so far:** Your L1 answer is a (project › branch). That picks the level steps; it does not change this rule.
7. Every write stores the author's UUID and the name at that moment — DL-438 item 5.
   - **In short:** What is asked: context, ruled: every write stores the author's id and the name they had then.
     - Ruled: every write stores who wrote it: their UUID AND their name at that moment (DL-438 item 5).
     - Example: agent 'orch-main-1' comments today. Next week a new agent takes the name 'orch-main-1'. Old comments still show the first agent, by its UUID.
     - Why: names get reused; history must stay true.
     - Today: an author is just a text label, and the word 'developer' is built in at three places (I1).
   - **Words used:**
     - *UUID*: A long unique id that never repeats, e.g. 3f2a…
     - *author*: Who wrote a card, comment or change: you or an agent.
8. Board embeddings are off by default and opt-in (DL-531 item 6); on for you (DL-593 item 1). While on, every board item is embedded (DL-466 item 2). Embeddings fail loudly — HYLLA §1.
   - **In short:** What is asked: context, ruled: every card is embedded while embeddings are on.
     - Ruled: off by default, offered in the first-run tutorial (DL-531 item 6). Keyword search only while off.
     - Ruled: every card is embedded while embeddings are on (DL-466 item 2).
     - Ruled: when embedding fails, it fails loudly and stops; never a quiet gap (HYLLA §1).
     - Ruled (DL-623 item 4): an embed that fails says so loudly when it fails. A search then uses keyword plus what did embed, and warns you of the limits. It never refuses ([B14](#b14)).
     - Example: the embedding service is down when a card is embedded. You see an error then. A later search still answers, and says what it could not use.
   - **Words used:**
     - *embedding*: Numbers that capture a text's meaning, for search by meaning.
9. Audit records; it never judges — DL-467 item 4.
   - **In short:** What is asked: context, ruled: audit records and never judges.
     - Ruled: audit records; it never judges (DL-467 item 4).
     - Hylla builds no auditing agent into it. Your own workflows read it and judge.
     - Today: after every workflow run, the engine still writes a 'report' into the audit log. Its judging slots (findings, discrepancies, root cause) are written EMPTY: `findings: Vec::new()`, `discrepancies: Vec::new()`, `root_cause: RootCause::Undetermined` (audit_workflow, crates/hylla-workflow/src/audit_agent.rs). Suspects are empty too, because no self-checks are claimed (`claimed: Vec::new()`, crates/hylla-runtime/src/run_audit.rs). Only each agent's share of the work is filled.
     - Your ruling says those empty judging slots must go. That is settled; U3 builds it in Wave 3.
     - U3 asks whether Hylla ships one editable example 'judge' workflow, off by default, and the new SPEC wording.
   - **Words used:**
     - *judge*: Decide whether a run went well or badly.
10. From a board item, the real code is one step away — DL-467 item 5.
    - **In short:** What is asked: context, ruled: from a card, the real code is one step away.
      - Ruled: from a card, the real code is one step away, on desktop, phone and MCP (DL-467 item 5).
      - Example: tap the link on a card; the editor opens at reach() in card.rs. An agent: one tool call from the card gets the code.
      - Today: the board shows no code links, and nothing opens a node in the editor (B12).
    - **Words used:**
      - *one step*: One tap, or one MCP tool call.
    - **Why:** Ruled. Not a choice. How it is built is B12.
11. NO SILENT CAPS — HYLLA §1.
    - **In short:** What is asked: context, ruled: no silent caps.
      - Ruled: NO SILENT CAPS (HYLLA §1).
      - If a list or search is cut short, Hylla always says so. It never quietly shows part of the answer as if it were all.
      - Example: a board search hits its limit at 50 cards. The screen says '50 shown, more exist'.
      - Today's gap: the graph walker quietly drops links whose far end it cannot find, with no count (F5).
    - **Words used:**
      - *cap*: A limit on how many results come back.
      - *walker*: The code that follows links from node to node.

**Proposed, needs you**
1. One address for any node: the artifact, its branch and the path to the thing (`artifact@branch/path`), plus an optional pin to one version ([F2](#f2)).
   - **In short:** What is asked: context, proposed: one address form artifact@branch/path (+ pin); you answer it in F2.
     - Proposed: one address form for any node: artifact@branch/path, plus an optional version pin.
     - Example: bage@main/src/lib.rs/parse. With a pin: that, as of snapshot 12.
     - Boards and logs get ids like board:<project id> and audit:<project id>.
     - A small table in settings says which file holds which artifact. The address names no file, so splitting or restoring a file breaks no link.
     - Not a choice here. You answer it in F2 (it also needs a new ruling about DL-301).
     - Your 2026-10-30 answer (F2, U2): a target's logical identity and its version, git, snapshot and window information survive store placement. Users choose shards and separate stores.
     - Why DL-301 is involved: this address is unique across ALL of Hylla, not just inside one project. So a yes in F2 needs a new ruling that replaces DL-301's 'only within a project'.
       - DL-301 tied that rule to per-project TOML files, and later rulings removed those files.
   - **Words used:**
     - *artifact*: one thing Hylla has read in, on one branch, e.g. the bage code on main.
     - *snapshot*: one numbered read-in of an artifact, e.g. the 12th time Hylla read bage.
     - *DL-301*: your older ruling that an id needs to be unique only inside one project, with the project name making it unique overall.
     - *branch*: A git branch, e.g. main or work/ka.
     - *pin*: Fixing a link to one past version instead of the current one.
   - **Why:** Context: the writers propose it because every link across files needs an address, and today's node ids already use this form.
2. A link between stores is an edge to a local anchor that holds that address ([F1](#f1)).
   - **In short:** What is asked: context, proposed: a cross-store link is an edge to a local anchor; you answer it in F1.
     - Proposed: a link between files is an edge to a local anchor that holds that address.
     - Example: in the bage board file, a small anchor node says 'bage@main/src/lib.rs/parse'. The card's DEPENDS ON edge points at the anchor.
     - Not a choice here. You answer it in F1: does this count as 'connecting by edges' (DL-466 item 1)?
   - **Words used:**
     - *anchor*: A small stand-in node in the same file, holding only the far address (and, if you allow, a last-seen title).
   - **Why:** Context: today's readers silently drop an edge whose far end is in another file. An anchor is always in the same file, so nothing vanishes.
3. One walker (the code that follows links): it checks reach at every step, and reports every limit it hit and every link it could not follow ([F5](#f5)).
   - **In short:** What is asked: context, proposed: one walker for all graph screens; you answer it in F5.
     - Proposed: one walker for every graph screen.
     - It checks reach at every hop, and reports every limit and every link it could not follow.
     - Example: the board graph view, the decision chain and board search all use the same walking code.
     - Not a choice here. You answer it in F5.
   - **Words used:**
     - *walker*: The code that follows links from node to node.
     - *hop*: One step along one link.
   - **Why:** Context: you ruled one traversal for every graph (DL-336 item 1). One walker also fixes today's silent drop in one place.
4. Access handed down to a helper agent may only get narrower, never wider. A Tillsyn practice (Tillsyn D3), not in DL-438 ([L1](#l1)).
   - **In short:** What is asked: context, proposed: reach is handed down only narrower; it sits with L1.
     - Proposed: an orchestrator can hand reach down only narrower, never wider.
     - Example: the main orchestrator starts a helper for branch work/ka. The helper gets work/ka or less, never all of main.
     - This is a Tillsyn practice. It is NOT in your ruling DL-438.
     - Not a choice here. It sits with L1.
   - **Words used:**
     - *hand down*: When one agent starts another and gives it access.
     - *Tillsyn D3*: The 'Levels and reach' part of the Tillsyn comparison notes.
   - **Why:** Context: in Tillsyn, when narrowing broke, every orchestrator fell back to reaching the whole project. The writers want that never to happen here.
   - **Your answer so far:** Your L1 answer is a (project › branch); the L1 Rec was c (project › sub-project › branch › card). Your answer picks the level steps. It does not say yes or no to 'only narrower', which is still open.
5. What a search does when an embed failed ([B14](#b14), ruled); one embedding runtime ([Q2](#q2)).
   - **In short:** What is asked: context: B14 is ruled; one embedding runtime (Q2) is proposed.
     - Two points about embeddings:
     - 1. Ruled (DL-623 item 4): an embed fails loudly when it fails. A search never refuses: it uses keyword plus what did embed, and warns of the limits. See B14.
       - Example: the service is down for an hour. Cards still save. A search answers with keyword results and says what it could not use.
     - 2. One embedding runtime for everything, not two. Today there are two (one for content, one for summaries). Q2 covers which clean-ups go first.
     - Not a choice here. Answer Q2 there.
   - **Words used:**
     - *embedding runtime*: The code that sends text out to be embedded and stores the result.
     - *outage*: The embedding service is down or unreachable.
   - **Why:** Context: you ruled B14, so failure is loud and search keeps working. One runtime means the board does not add a third way to embed.
6. "Any node opens in its home view" is wider than DL-467 item 5 ([B12](#b12)).
   - **In short:** What is asked: context, proposed: any node opens in its home view, wider than DL-467 item 5; you answer it in B12.
     - Proposed: ANY node opens in its home view: code in the editor, a file in the viewer, a paper in its reader.
     - Your ruling DL-467 item 5 only says: from a card, the real code is one step away.
     - So this goes wider than the ruling. That is why it needs you.
     - Not a choice here. Answer in B12.
   - **Words used:**
     - *home view*: The screen a thing normally opens in: code in the editor, a paper in its reader.
   - **Why:** Context: the writers want one opener for every kind of node, not just code from a card.

**Declared by users**
- **In short:** What is asked: context: what users declare in settings, ruled and proposed.
  - These are yours to set, as data in settings. Hylla never builds them in.
  - Already ruled as yours:
    - card kinds and their colours;
    - columns, and which ones count as 'started' and 'finished';
    - an agent's name;
    - how long to wait for a mention to be received;
    - how long a command may be silent before you are told;
    - embeddings on or off (board embeddings off by default, DL-531 item 6), and which model;
    - which columns show, and in what order, on each device (DL-531 items 2-3);
    - a project's resources;
    - the failure list audit uses;
    - how long audit keeps raw rows.
  - Proposed only, needs your yes:
    - project kinds (P2);
    - lagom limits per level (L1);
    - the default agent name pattern, e.g. {project}-{branch}-{kind}-{n} (I3).
  - Example: you add a 'Review' column and mark it as 'started'. No code change.
- **Words used:**
  - *declared*: Set by you as data, editable any time, never compiled into Hylla.
  - *failure taxonomy*: The list of names for kinds of failure, e.g. 'tool error', 'timeout'.
  - *retention*: How long old audit rows are kept before they are deleted.
  - *lagom limit*: The most an agent at one level is allowed to do.
- **Why:** Context. This is the other half of DL-402: users declare prompts, workflows and the lists they use; Hylla only enforces them.
- card kinds — DL-452, DL-312
- columns and their started/finished flags — DL-312, DL-424 item 3
- colours — DL-452
- an agent's name — DL-438 item 4
- receipt timeout — DL-439 item 7
- silent-command time — DL-448 item 3
- embeddings on/off and the model — DL-466 item 2, DL-161; board default off — DL-531 item 6
- column order and hidden columns — DL-531 items 2-3
- resources — DL-466 item 4
- failure taxonomy — DL-312
- retention — SPEC INV-214
- **proposed only:** project kinds ([P2](#p2)) · the most each level may do (lagom ceilings per level, [L1](#l1)) · the agent name pattern ([I3](#i3))

**Shapes:** [F2](#f2), [F1](#f1), [F5](#f5), [L1](#l1), [B14](#b14), [Q2](#q2), [B12](#b12), [P2](#p2), [I3](#i3)

> **Evan, 2026-10-03 00:57:** so, this is, the "simple" we build and limit to 4/4 and the other path is the "complex" option?

> **Evan, 2026-10-03 01:23:** see my comment in chat about this!

---

<a id="map"></a>
## Map

F foundation · P projects · L levels · I identities · B board · U audit · K keys and egress (valv) · T terminal · A applets · S sharing, search, nav · Q code quality · D tooling · V visual · O other.
"Answer first" = decisions to settle before this one. It is not the DEPENDS ON edge.

- **In short:** What is asked: context: the index of every decision, with its Rec and what to answer first.
  - This is not a choice. It is the index: one row per decision.
  - Rows marked **Ruled** or **Answered** are settled; read them only for the detail.
  - Each row: the id (tap to open), the question in a few words, the Rec, and 'Answer first'.
  - Start with rows whose 'Answer first' is a dash (—). Nothing comes before them, e.g. F2, P6, Q1, T2.
  - Write your answers at the bottom, in YOUR ANSWERS. 'ok' accepts the Rec.
  - The rows, by section:
    - F foundation: how links cross files, addresses, version ids, the walker, link kinds, function ids, comments on code, what a change affects, a current graph per branch, the top-level summary.
    - P projects, 13: where a project lives, what it can be, sub-projects, branches, resources, the .hylla/ import, moving a card's files, secrets, which Claude account a project's agents use, how Hylla routes agent calls.
    - L levels, 5: what a level is, main above branches, where reach is checked, parent and child projects, how an agent gets its level.
    - I identities and recipients, 8: authors, what one agent is, names, structured recipients, the Send button, locking an agent, the word 'orchestrator'.
    - B board: board files, branches, BLOCKED BY, DEPENDS ON and its name, plans and made, card kinds, sending, drafts, card rules, views, the decision chain, embeddings, search, moving a card, the fold, a card linked to a GitHub issue, markup from a card, watches and notification types, communication vs execution cards, a Waiting-for-agent column, nesting and how strict.
    - U audit, 7: what the log holds, shared or per project, no judge, the event log, keeping old rows, interactive agents, searching the log.
    - K keys, egress and capture (valv), 11: what of valv the MVP needs, where valv sits, where the key holder runs, how a key reaches the call, the scan, what capture reads, the API watcher, the sandbox (held secrets and system harm, not a network gate), levels, the red-team list, the phone.
    - T terminal: listing and killing terminals, scroll-back, phone wrapping, names, a terminal's project, phone Paste, terminals in the graph, silent commands, protected folders, small items, controlling every process Hylla starts, terminal history.
    - A applets · S sharing, search, navigation · Q code quality · D tooling · V visual · O other.
  - Rows with nothing to answer first: F2, F6, F11, P6, P9, P13, I5, B17, B23, K1, T2, T3, T6, T10, Q1, Q3, Q5, D1, D2, D3, V1, V2, V3, V4, O1, O3, O5.
- **Words used:**
  - *Rec*: the writers' recommendation.
  - *Answer first*: decisions to settle before this one. This is NOT the DEPENDS ON link.
  - *Needs you*: a call only you can make (DL-348 item 11).
- **Why:** so you can see every question on one screen and pick an order.

| Id | Question | Rec | Answer first |
|---|---|---|---|
| [F1](#f1) | How a link crosses stores | Needs you: a link to a small stand-in node (anchor) in the card's own file, holding the far address; it also keeps the last-seen title, as a hint | [F2](#f2) |
| [F2](#f2) | The address; which file holds what | Answered (2026-10-30): b + c. The address names the thing, never the file (`artifact@branch/path` plus an optional version pin; a store registry in settings). Users choose shards and separate stores; content links across stores without copying; identity and its version, git, snapshot and window information survive store placement. A paper not yet ingested is linked by its address or path, shown as not ingested, and ingested later by core on request | — |
| [F3](#f3) | Target changed: follow or pin | Answered: the link opens current code, marked when it changed, with the earlier version one action away, like git; it follows renames and moves; 'made' and audit links stay on the version they saw. A card is a work order, not code: a code change never versions an unchanged card. History is always visible | [F2](#f2) [F4](#f4) [F1](#f1) |
| [F4](#f4) | When version ids get their own columns (DL-217 UUID columns) | Needs you: on cards and board links in the one data step; on code at the doc-comment re-ingest (D3, board Q21); code summaries that re-ingest does not touch are kept | [D3](#d3) (corpus half) [Q2](#q2) |
| [F5](#f5) | One walker | Grow today's walker, the code that follows links (`neighbourhood`): check reach at every step; count and name every link it cannot follow | [F1](#f1) [L3](#l3) [F6](#f6) |
| [F6](#f6) | Edge kinds fixed or declared | Link kinds fixed; you declare card kinds | — |
| [F7](#f7) | Do code ids survive re-parse | Partly proven: renames keep the first id. Still owed: the probe after the doc-comment change (D3) | [D3](#d3) |
| [F8](#f8) | Comments on any node | A board comment, linked to a stand-in node (anchor) for the code | [F1](#f1) [F7](#f7) [L1](#l1) [U2](#u2) |
| [F9](#f9) | A change shows everything it affects | New (2026-10-09): GDD finds a changed node's consumers automatically, for summaries and for the agent, so it fixes and tests what the change touches | [F1](#f1) [F3](#f3) [F11](#f11) |
| [F10](#f10) | Every branch and workflow gets its own always-current graph | Discuss in the session: freshness proved per answer; a stale graph refuses | [F9](#f9) [P4](#p4) [U3](#u3) |
| [F11](#f11) | The top-level summary ("summary of summaries") | Plan together; DL-348 item 3 is amended by DL-666 item 5; configurable checker per DL-667/668, confidence in its verdict, reuse only on a confident still-valid result; fixtures test false reuse (DL-586, DL-590) | — |
| [P1](#p1) | Where a project lives | Needs you: a typed table of projects in settings.db (`projects`); needs a new ruling amending DL-294 | [F2](#f2) [P6](#p6) |
| [P2](#p2) | What a project can be | Folder, artifacts, or both | [P1](#p1) [Q3](#q3) |
| [P3](#p3) | Sub-projects | Stored parent, filled from folders | [P2](#p2) |
| [P4](#p4) | A project's artifact branches | Each entry names its branch | [P2](#p2) |
| [P5](#p5) | Resources | Listed on the project; cards link by DEPENDS ON (name: B5) | [P1](#p1) [F1](#f1) [F2](#f2) [B4](#b4) |
| [P6](#p6) | "Branches or spaces" | a: you meant git-style branches for any work; only you can confirm | — |
| [P7](#p7) | Importing a project's own settings folder (`.hylla/`) | Ruled (DL-491 item 4): imported into settings.db for that project, with your approval; your local settings win; an imported agent limit (lagom policy) can only narrow (proposed) | [P1](#p1) |
| [P8](#p8) | What the first import carries | Ruled (DL-491 item 4): the five kinds plus skills and project defaults. Needs you: each applet's description file (manifest) | [P7](#p7) [A1](#a1) |
| [P9](#p9) | Move this Mac's own files out of the project folder (`.hylla/`) | Check Claude Code's memory docs first (with Context7), then move the files | — |
| [P10](#p10) | Move or delete a card's files once projects exist | Discuss in the walkthrough; build after projects. A move carries the card's link; a delete leaves "attachment deleted"; a missing file gets its own "can't be found" error; never slows the app | [P1](#p1), [P2](#p2), [P7](#p7), [F3](#f3), [P9](#p9), [B16](#b16) |
| [P11](#p11) | Secrets: where keys live and who can read them | Mostly answered by DL-624: valv the only key holder; one stored copy per key, mapped per project, level, space, agent or applet with your approval; RM34 binding MVP (6a, ruled, DL-624 item 3); only short-lived minted keys later (6b, DL-624 item 7). Still to discuss: sources, rotation reminders, Linux | [P7](#p7) [K1](#k1) |
| [P12](#p12) | Which Claude account a project's agents use (work and personal) | Needs you. NOT built today. Seats split: b, map a name to a name (keeps DL-164), or c, store a folder path for listed account-folder names in local settings only (amends DL-164). Stopgap a: one account per Hylla launch, labelled. Live check first | [P1](#p1) [P11](#p11) [P13](#p13) [K2](#k2) [K8](#k8) [K9](#k9) [T5](#t5) |
| [P13](#p13) | Native agent routing: addresses, models, pickers | Answered (DL-623 item 2): Hylla builds its own routing channel, modelled on opencodex; ChatGPT sign-in included; users follow each endpoint's terms; MVP harness Claude Code only. Requirements (card 0ba2de31): per-session model, never global settings; tool search on; prompt caching; no whole-conversation resend; aliases survive retirements; provider choice and sign-in on one smooth Settings screen, never numbered CLI prompts (his words); from orch's Risks (not yet confirmed by you): no CA intercept, an authenticated port, tokens in valv. opencodex is a temporary tool, not a dependency. Walkthrough: no CA intercept vs valv's local CA | — |
| [L1](#l1) | What a level is | You chose a: project › branch (Rec was c: project › sub-project › branch › card); three side questions still open | [P3](#p3) [P6](#p6) |
| [L2](#l2) | Is the main branch above the other branches (`main`) | Answered (2026-10-30): by default, yes. The project's top agent works across the project's branches. The user may choose its name and change its reach per project, in workflows and in the declared .hylla project and local JSON settings; lagom enforces the declaration | [L1](#l1) |
| [L3](#l3) | Where reach is enforced | lagom locks each agent to a project, a level and its id (a pin), and the board code checks reach on every read and write (`reach()`); fix the four reads that skip the fence | [L1](#l1) [I7](#i7) [L2](#l2) [L4](#l4) [B1](#b1) [U2](#u2) |
| [L4](#l4) | Parent reaches children | Answered (2026-10-30): hierarchy and nesting define default reach; an agent may act on everything below its level, across branches. Users change that reach in workflows and settings; lagom enforces what they declare | [P3](#p3) [B1](#b1) [L1](#l1) |
| [L5](#l5) | An agent's level, and who approves it (board Q24 points 2-5, plus one) | Answered 1-4 (DL-534 item 7): you OR the orchestrator above sets the level; no reading the level above; sibling boards hidden; you are above every level. Point 5 (who approves a new orchestrator) open | [L1](#l1) [L2](#l2) [I7](#i7) |
| [I1](#i1) | People, agents, authors | People and agents as two lists; each write keeps id + name | [P1](#p1) |
| [I2](#i2) | What one agent is | Answered (DL-535 item 1): ids are UUIDv7; a restarted or compacted agent keeps its id, each restart logged. Open: when a terminal agent's id is minted | [I1](#i1) [T1](#t1) |
| [I3](#i3) | Names | Default template; freed at session end (unique everywhere is ruled); names may repeat over time (DL-534 item 7, DL-438 item 5) | [I2](#i2) |
| [I4](#i4) | Recipients (To:) | DL-636/637/643: one combined change, ships with projects and levels; no flat interim release. Shared structured recipients and stable ids; provisional declared ended rule; pending items retained; declared recovery and restart-safe blocks | [I2](#i2) [L3](#l3) [L5](#l5) [I3](#i3) [I5](#i5) [I8](#i8) [B1](#b1) [B8](#b8) |
| [I5](#i5) | Headless delivery | Run a small test first: does an addressed item reach an agent with no terminal through the channel | — |
| [I6](#i6) | Target before Send | Preview all selected recipients and projects; declared reach governs choices; cross-project picker layout open | [I3](#i3) [B8](#b8) [S1](#s1) [S7](#s7) |
| [I7](#i7) | Pinning an agent | The app locks the agent in each Hylla terminal; an agent started outside Hylla is matched by its exact folder | [P1](#p1) [P2](#p2) [P3](#p3) [I2](#i2) [K8](#k8) [T5](#t5) |
| [I8](#i8) | Retire the author word `orchestrator` | Needs you: yes, each orchestrator writes under its own id and name; needs a new ruling replacing DL-413 item 3 | [I1](#i1) [I2](#i2) |
| [B1](#b1) | Board file per project | Yes, one file each | [P1](#p1) [F2](#f2) |
| [B2](#b2) | The board's branch | One board on main; each card names its branch | [B1](#b1) [F2](#f2) [L5](#l5) |
| [B3](#b3) | BLOCKED BY (a wait) rules | Refuse loops, even across boards; a wait on another project's card goes through an anchor (a stand-in); a capacity group is a parent card; you, or a workflow step you declared, may shift a wait | [F6](#f6) [F1](#f1) [F5](#f5) [L3](#l3) [B1](#b1) [B23](#b23) |
| [B4](#b4) | DEPENDS ON targets and storage | Board links get their own stored label; targets must exist | [F1](#f1) [F7](#f7) [F2](#f2) [F3](#f3) |
| [B5](#b5) | DEPENDS ON's name | Rename, and store the new word too; the word is chosen in [Naming](#naming) | [B4](#b4) |
| [B6](#b6) | Plans and made links | Q1 open: separate plans/made from DEPENDS ON. Q2 ruled (DL-644/650/655): picker links use structured `links` plus `refers_to` edges; text is never parsed back | [B4](#b4) [F3](#f3) [F2](#f2) |
| [B7](#b7) | Card kinds and fields (board Q22 e) | Answered (DL-534 item 6): Tillsyn's set as sensible defaults, discussed with you, customised per project. Open: card title prefixes (Q:/N:/C:) | [P7](#p7) |
| [B8](#b8) | What you send (board Q22 a-c) | Answered (DL-636): only structured recipients receive the message; body text never routes; Respond / Respond all stay; unsent text never enters the board; an answer closes a question | [I1](#i1) [B23](#b23) |
| [B9](#b9) | Drafts across devices (board Q22 d) | Answered (DL-635): live shared typing; stale edits refused with text kept | [S2](#s2) [B8](#b8) |
| [B10](#b10) | Card rules | DL-636: declared dependent work stays blocked until declared resolution, across restart; parent-child automatic waits remain open | [L1](#l1) [B3](#b3) [B1](#b1) [B2](#b2) [B23](#b23) |
| [B11](#b11) | The board view | Ruled (DL-531, DL-534 item 4): Waiting on you is the first column; columns reorder and hide; Trello-like on phone and iPad. Order: last update, newest first; activity always moves a card to the top; pinning = top only (DL-616 item 1, DL-619 items 2-3). Still open: path line, branch chips, sub-project rows | [P3](#p3) [B2](#b2) [L1](#l1) [S1](#s1) [B23](#b23) |
| [B12](#b12) | Board graph view, one step to code | Build plan a; agents reach code in one step (e1b); if the F7 test fails, links reach only the file until the doc-comment fix (D3) lands (e2a). Needs you: both exceptions and the hover clash. Answered since: ELK removed (DL-616 item 2); cosmos to the latest stable older than 72 h (DL-593 item 2); the board Graph moves onto the Code renderer; the Code tab shows the most recent structural ingest of Hylla (DL-617) | [F1](#f1) [F5](#f5) [F3](#f3) [F7](#f7) [B4](#b4) [S4](#s4) |
| [B13](#b13) | The decision chain | Each new ruling gets a decision card; the chain is a live query from it | [B3](#b3) [B4](#b4) [F5](#f5) [F9](#f9) [B6](#b6) [B7](#b7) [B10](#b10) [T7](#t7) |
| [B14](#b14) | Board embeddings | Ruled off by default, opt-in in the tutorial (DL-531 item 6). Ruled (DL-623 item 4): fail loud at ingest; search falls back to keyword plus what did embed, warns of the limits, never refuses. Ruled (DL-625 item 4): your override may publish a limited ingest, declared, loud and labelled; amends DL-161 | [B7](#b7) [K3](#k3) [K5](#k5) [Q2](#q2) |
| [B15](#b15) | Board search | Ruled (DL-531 item 5, DL-560): one search call, MCP and app; any mix of column, state, group, keyword, vector; keyword only while embeddings are off; one shared ranking | [B14](#b14) [F5](#f5) [B1](#b1) [B23](#b23) |
| [B16](#b16) | Move to project | Create there, then archive here; crash-safe order | [B1](#b1) [F3](#f3) [B10](#b10) |
| [B17](#b17) | An old 'fold' rule that clashes with a newer one (clash C4) | Record that the newer ruling (DL-336 item 5) replaces it; delete the unused fold code (`Board::fold`) | — |
| [B18](#b18) | A card linked to a GitHub issue, kept in sync (your idea, 2026-10-06) | Discuss first. Debated Rec: after the board push; Hylla polls each linked issue, no webhooks; a narrow key; GitHub alone closes the card; a clash asks you | [F1](#f1) [P1](#p1) [P11](#p11) [B7](#b7) [I1](#i1) [P12](#p12) [B10](#b10) [K4](#k4) [K5](#k5) [D1](#d1) |
| [B19](#b19) | Mark up any file from a card, and comment on a part (DL-571, DL-577, MVP) | Ruled: Hylla's own phone viewer for all card files, swipes between files and back to the card; Mark up opens Apple's tools on a copy. DL-662/664 amend DL-585 item 8: dismissal there applies only inside markup; probes still required | [F8](#f8) [B7](#b7) [P10](#p10) [A5](#a5) |
| [B20](#b20) | Watch cards, columns and the board | DL-633: explicit watches; Waiting on you default; editable types and sender filters; per-device snooze; approval for user settings; setup offers defaults or customization | [I4](#i4) [B7](#b7) [B11](#b11) [K5](#k5) [B23](#b23) |
| [B21](#b21) | Communication cards vs execution cards | Ruled (DL-584); plan how Hylla offers it to users | [I1](#i1) [B7](#b7) [B11](#b11) |
| [B22](#b22) | A "Waiting for agent" column | Plan with the board view; ended-recipient recovery and release follow workflow permissions and resolution rules (DL-636); manual moves meanwhile (DL-561) | [I4](#i4) [I8](#i8) [B11](#b11) |
| [B23](#b23) | Nesting: sub-cards, replies on replies, how strict | Ruled (DL-642/665): cards/comments nest; questions are marked comments closed by replies. Sub-cards nest inside parents by default with a child-status bubble; separate cards with parent chips are optional. Children keep their columns; attach/detach keeps identity. Narrower rules win; agents only tighten. Lift-above versus Lift-own and field storage remain open | — |
| [U1](#u1) | What the audit log holds, as a graph | Needs you: each run and session is a node; the raw tool calls stay rows under their run; nothing is ever edited, only added (append-only); the log holds no findings of its own | [F1](#f1) [F3](#f3) [P11](#p11) [P13](#p13) [I1](#i1) [T11](#t11) |
| [U2](#u2) | Audit per project; how corpus stores are placed | Audit per project (DL-301). Answered (2026-10-30): users choose shards and separate stores; content links across stores without copying; cross-corpus concept connections work across shards, locally and in the organization design | [F2](#f2) [P2](#p2) [P5](#p5) |
| [U3](#u3) | No judge built into audit | Needs you: the engine stops judging now; ship one example judging workflow, off by default; a run whose log record is missing still counts as failed ('fails closed') | [B7](#b7) |
| [U4](#u4) | Workflow event log | Into the audit log, in the workflow redesign | [U1](#u1) |
| [U5](#u5) | Retention against links | Raw rows prune; run nodes stay; say "pruned" | [U1](#u1) [K7](#k7) [T7](#t7) |
| [U6](#u6) | Interactive agents in the log | Needs you: yes, an agent you start in a terminal is logged too, as a live run under its id; this widens a ruled scope | [I2](#i2) |
| [U7](#u7) | How your workflows search the log | Fields plus keywords, both in Wave 7; cross-project search needs you | [U1](#u1) [L3](#l3) [B14](#b14) [B15](#b15) [K7](#k7) [S6](#s6) |
| [K1](#k1) | What of valv Hylla's MVP needs | Answered (DL-621 item 1, DL-624): all of valv is MVP for the product; Hylla's MVP waits on it; our dev keeps today's setup until valv ships. RM34 binding MVP (6a, ruled, DL-624 item 3); only short-lived minted keys later (6b, DL-624 item 7) | — |
| [K2](#k2) | Where valv sits; who holds provider keys | Answered a (DL-622 item 1, DL-624 item 2): a vault with a release channel and the only key holder; a held secret reaches only the outgoing call; export warns first; not a router, not a network gate | [K1](#k1) [P13](#p13) |
| [K3](#k3) | Where valv's key holder runs, and as which user | Answered a (DL-622 item 2, DL-624 item 1): a crate inside Hylla's process; a separate process only if evidence after MVP warrants it; passphrase until Hylla is signed, then Touch ID (no App Store needed); proven by test (a). Ruled (DL-626 item 2): a reveal takes Touch ID or Face ID, no typed "sudo" key; MVP supports biometric devices only; AI control of the computer is a stated known weakness | [K1](#k1) [K2](#k2) [T1](#t1) |
| [K4](#k4) | How a key reaches the model call | Answered b (DL-624 items 2 and 8): a held key reaches only the outgoing call; agents see names and descriptions only; DL-206 item 4 stands until valv ships, then only for keys valv does not hold | [K1](#k1) [K2](#k2) [K9](#k9) [P11](#p11) [P13](#p13) |
| [K5](#k5) | The local scan: what it covers, what a hit does | Answered 1d (DL-624 item 5): redact known keys and personal data, send, warn loudly; a look-alike fails loud (test fakes excluded); configurable. Rec 2b: Hylla's own model calls scanned too. Built-in rules add-only: for the valv talk | [K1](#k1) [K3](#k3) |
| [K6](#k6) | What capture reads | Both Anthropic Messages and OpenAI-compatible requests, plus OpenAI Responses for the ChatGPT route (DL-623 item 2); a copy of each answer, streams included; a secret in an answer is converted before the agent sees it (round 2) | [K2](#k2) [U1](#u1) [P13](#p13) |
| [K7](#k7) | Valv's capture and Hylla's API watcher | Ruled (DL-626 item 3): valv captures each model call and strips it; Hylla stores it, one record per call in its audit; Hylla's watcher counts and searches | [K1](#k1) [K6](#k6) [U1](#u1) [U6](#u6) |
| [K8](#k8) | Valv's sandbox: held secrets and system harm | Ruled (DL-624 items 4, 6, 9): not a network or tool gate; the sandbox stops reading held secrets and tool calls that could harm your system (DL-624 item 4); egress open, through valv; strict by default. Ruled (DL-626 item 2): a reveal takes Touch ID or Face ID, no typed key. Walkthrough: a local CA, against P13's "no CA intercept" | [K1](#k1) |
| [K9](#k9) | Who tells valv an agent's level | Hylla passes project, branch and id at spawn. Levels are a declared chain holding key mappings per project, level, space, agent or applet (DL-624 item 3); a profile is not a level | [L1](#l1) [L3](#l3) [L5](#l5) [I2](#i2) [P6](#p6) [T5](#t5) [A1](#a1) |
| [K10](#k10) | Valv's red-team list | The OrcaRouter guide's tests (a)-(e) and steps 5, 6, 8 and 9, with (b), (c) and step 6 rewritten for DL-624, plus Hylla's own | [K1](#k1) [K3](#k3) [K4](#k4) [K5](#k5) [K7](#k7) [K8](#k8) [K11](#k11) |
| [K11](#k11) | The phone and valv | Ruled (DL-626 item 1): the phone can do everything valv allows on the Mac, a new key after a leak included, with Face ID plus your Hylla identity; narrows DL-349 item 4 to the hidden API-key chat | [K8](#k8) |
| [T1](#t1) | Who lists and kills terminals | Ruled (DL-645/653/656/659–661): the session daemon keeps the list and closes terminals for every device and MCP; no device ownership. Safe daemon discovery under lagom and folder learning remain open | [K8](#k8) |
| [T2](#t2) | Scroll-back after restart | Ruled (DL-534 item 3): full phone history in the sessions daemon with `alacritty_terminal`; the redraw stopgap is deleted in that lane (DL-535 item 9). Ruled DL-573 item 1: the cover bar never hides history rows | — |
| [T3](#t3) | Wrapping on the phone | Needs you: measure with real Claude Code and keep DL-361; taking the size on open needs a new ruling | — |
| [T4](#t4) | Terminal name vs agent name | Needs you: the terminal keeps its folder-and-command name (DL-462), with the agent's name beside it | [I3](#i3) [T1](#t1) [T5](#t5) |
| [T5](#t5) | A terminal's project | The folder it opened in; the active project as fallback | [P1](#p1) [P3](#p3) [T1](#t1) [S1](#s1) |
| [T6](#t6) | Phone Paste | Ruled (DL-522), not proven on device: long-press paste landed; the Paste KEY is not proven fixed (card 89ee857a) | — |
| [T7](#t7) | Terminals in the graph | 1a: the audit log keeps the one run record; 2a: a terminal is not a node, the agent in it is an identity | [I2](#i2) [U1](#u1) [F1](#f1) [I1](#i1) [U6](#u6) |
| [T8](#t8) | Silent commands | Keep your NOTIFY answer (tell you, never stop it); extend the long-command notice; a "quiet is normal" mark | [Q1](#q1) |
| [T9](#t9) | Protected folders for agents (board Q12) | Answered (DL-535 items 3, 6): an editable default rule keeps agents out of Downloads, Documents and Desktop | [K8](#k8) [Q1](#q1) |
| [T10](#t10) | Smaller terminal items | Keys panel never covers the terminal; one keyboard tracker; counted work (DL-547). Open: key labels (card 28bf1880). Drop catch built (DL-542); Photos and Safari drops: card aa0e64c8. Terminal font: card e7164c53 | — |
| [T11](#t11) | Every process Hylla starts is controllable | Decide with valv's research in hand (DL-553) | [L5](#l5) [K8](#k8) [T1](#t1) |
| [T12](#t12) | What terminal history Hylla keeps | Decide items 1–4 in the prototype talk; item 5 maybe after release | [T2](#t2) [U5](#u5) [K5](#k5) |
| [A1](#a1) | What an applet is | Ruled (DL-665 item 4): runtime separate from its source project, explicitly linked, with no inherited source access. A source project tagged 'applet' remains an option, not a settled shared runtime record | [P1](#p1) [P2](#p2) [P3](#p3) [B1](#b1) [S4](#s4) |
| [A2](#a2) | What an applet reads | Needs you: own data plus pinned host queries proposed; retained-result scope and invalidation unresolved under broad project-data retention | [A1](#a1) [P5](#p5) [P4](#p4) [U2](#u2) |
| [A3](#a3) | Applet data and the graph | Needs you: an applet's saved data stays its own, outside the 'every store is a graph' rule (DL-466); what it does is logged in audit | [A1](#a1) [U1](#u1) |
| [A4](#a4) | Applet sync | Proposed owner split for user-marked offline applets' own data and packaged runtime assets; reconcile with desktop authority while open and linked, changes only, background sync off by default, optional where the platform permits | [A1](#a1) [A2](#a2) |
| [A5](#a5) | Applet settings, hosting, sharing | Accept all five parts: settings, one way to run, close the any-file hole, share by git with the trust prompt, no gallery | [P8](#p8) [A2](#a2) [S9](#s9) |
| [A6](#a6) | The applet-session list | Wait for the applet design session; run the device test first | [A1](#a1) [B19](#b19) [K8](#k8) [A2](#a2) [A7](#a7) |
| [A7](#a7) | AI from applets: agent API, tool builder, read-aloud, mods | New (2026-10-09): one easy local Hylla API for agents (harness or direct OpenAI-compatible), a tool builder, a read-aloud voice, and Hylla's own mods. Plan in the prototype session | [A1](#a1) [A2](#a2) [P13](#p13) [L3](#l3) [K2](#k2) [O2](#o2) |
| [S1](#s1) | Active project | Per device; never moves itself | [P1](#p1) |
| [S2](#s2) | Open files across devices | The Mac holds open files; phone retention follows device/project choices, files opt-in, changes only; source replication and offline file-edit scope unresolved; proposed typist control, grouped by project | [S1](#s1) [T3](#t3) |
| [S3](#s3) | The bell | Board items as nodes; measure notices; no cap. Comment notices and escalation are ruled and built (DL-546 item 5); notices kept with no hidden limit (DL-614) | [B1](#b1) [I4](#i4) [B14](#b14) [B20](#b20) [T8](#t8) |
| [S4](#s4) | What a tap does | Switch that device, open in place, one Back | [S1](#s1) [S8](#s8) |
| [S5](#s5) | Cmd+F | One search box with small visible buttons for what to search (chips), Files first | [S6](#s6) [B15](#b15) [T1](#t1) |
| [S6](#s6) | Search scope | Needs you: search the folder open in the explorer, never your whole home folder; Widen may reach all your projects (DL-521 items 4-5 support this). Ruled DL-573 item 2: no file-count cap | [P2](#p2) |
| [S7](#s7) | Project marker | Each project stores one colour slot from the theme's palette; the theme draws it | [P1](#p1) [T4](#t4) [V3](#v3) |
| [S8](#s8) | One way back | One list per device of where you have been (nav store): every open adds a step (a push), Back removes one (a pop) | [Q3](#q3) |
| [S9](#s9) | Which sharing is MVP (board Q10 c) | Devices now; people by git + `.hylla/` | [P7](#p7) |
| [Q1](#q1) | Look for existing code before writing new (board Q35 A) | Yes, and a check enforces it: a lane that writes a second version of an existing job fails its independent check, unless a written reason (WHY) says the first cannot be extended | — |
| [Q2](#q2) | Which code clean-ups come first (board Q35 B) | Only the clean-ups the board push would otherwise copy, done by growing the one SQLite storage code (`hylla-sqlite`); the lane that touches the rest cleans it | [Q1](#q1) [I2](#i2) |
| [Q3](#q3) | Front-end prerequisites | The six front-end clean-ups get their own lanes, not the board lane | — |
| [Q4](#q4) | Show the spaghetti | Import the code review's findings as cards | [B4](#b4) [B7](#b7) [B6](#b6) |
| [Q5](#q5) | Rust skips | Install what each test needs; if it is still missing, the test fails, never a quiet skip | — |
| [D1](#d1) | The daily 07:00 watch (board Q28) | Ruled on card 924816fc (no DL yet): a scheduled GitHub workflow, nothing installed on the Mac; opens an issue and pushes to your phone | — |
| [D2](#d2) | When to take a named security patch (board Q10 b) | Answered a (DL-534 item 9): take it at once; tell your phone | — |
| [D3](#d3) | Which code unit owns a doc comment (board Q21) | Answered (DL-535 item 5): rules 2-6 adopted; rule 1 was DL-423 | — |
| [V1](#v1) | Board Q15 corner radius | Ruled no pills (DL-545), moderate not square corners (DL-551), rem units (DL-550); one --radius moves every corner. Corner size: confirm 0.625rem in the walkthrough | — |
| [V2](#v2) | Board Q16 text sizes | Answered a (DL-534 item 5): name the sizes now, cut one area at a time with screenshots; in rem (DL-550) | — |
| [V3](#v3) | Board Q17 status colours | Status colours become theme variables, with defaults and a contrast test | — |
| [V4](#v4) | A narrow window: which sidebar folds first | Ruled (DL-625 item 3): the right sidebar folds first; the left is navigation. Your set widths are kept (DL-606, DL-615) | — |
| [O1](#o1) | Board Q8 cont.: docs in summaries | Answered (DL-534 item 8): all six Recs stand | — |
| [O2](#o2) | Agent side panel, run-time workflows, a judge that combines several agents' answers (fusion judge) (board Q29 items 1-3) | Settle in the walkthrough (DL-535 item 8) | [U3](#u3) |
| [O3](#o3) | Board Q10 a: the two demos | Answered a (DL-535 item 2): both demos are release-blocking MVP | — |
| [O4](#o4) | How code formatters are set up (board Q33) | Answered (DL-535 item 4): the 8 compiled formatters stay for now; declared rows are decided before release. Open: the Rust edition bug | [Q1](#q1) |
| [O5](#o5) | Board Q14 when to talk | Close it | — |
| [O6](#o6) | Comparison extras | Only C6 is open (agents told only through the channel). C7 is overtaken by Apple push (DL-549); the memory-file delete is done (DL-535 item 7) | [I5](#i5) |

---

<a id="sec-f"></a>
## F · The foundation and the graph

- **In short:** What is asked: context: section F, how Hylla's data files link to each other (cards to code, addresses, versions, the walker, comments).
  - This section is the base under everything: how Hylla's data files link to each other.
  - Hylla keeps data in separate files: your code graph (corpus), each board, each audit log, settings. Users may also shard the corpus into several stores (2026-10-30, F2).
  - You ruled that every file except settings is a graph, and that links cross files (DL-466 item 1).
  - These questions decide how a cross-file link is stored (F1), what its address looks like (F2), what it shows when the target changes (F3), when version ids are added (F4), how links are followed (F5), whether link kinds are fixed (F6), whether code ids stay stable (F7), where a comment on code lives (F8), (F9) what a change affects, (F10) a current graph per branch, (F11) the top-level summary.
  - Example: a card in the board file links to the function parse_x in the code file. F decides how that link is written and followed.
  - Read first: F2 (the address of a thing), then F1 (how a link crosses files).
  - Then: F8 follows F1. F3 follows F2 and F4. F5 follows F1 and L3. F6 and F7 stand alone; F7 is a test to run, not a design choice.
  - Needs you: F1, F4. F2 and F3 answered 2026-10-30. The others each have a Rec (recommendation) you can accept as is.
- **Words used:**
  - *store*: one database file. Hylla has several: code (corpus), board, audit, settings.
  - *corpus*: everything Hylla has read in, as one graph.
  - *anchor*: a small stand-in node holding a far address.
  - *walker*: the code that follows links step by step.
  - *UUID*: a long unique id that never repeats.

<a id="f1"></a>
### F1 · How a link crosses stores

- **In short:** What is asked: should a card's link to code be stored as a link to a small local bookmark node (anchor) in the board file, and may that anchor keep the code's last-seen name?
  - Question 1: a a direct link into the other file · b (Rec) a link to a local anchor.
  - Question 2: t-yes (Rec) the anchor keeps a last-seen title · t-no it holds the address only.
  - The board and the code live in two different files.
  - Example: a card 'fix the parse bug' sits in the board file (work.db). The function parse_x it is about sits in the corpus file (hylla.db).
  - You ruled that files connect by links you can walk (DL-466 item 1).
  - But SQLite, our database, cannot draw a link from a row in one file to a row in another.
  - So: how do we store 'this card is about parse_x'?
  - Today the card just keeps the address written inside its own text data (a field called refs). It is not a real link, so the graph view cannot walk it.
  - Why it matters: eleven other decisions build on what we pick here:
    - F3 what a link shows when the code changes; F5 the walker; F8 comments on code;
    - P5 resources; B3 waits across boards; B4 how DEPENDS ON is stored;
    - B12 the board graph view; T7 terminal runs in the graph; U1 audit links; B18 cards linked to GitHub issues; F9 what a change affects.
  - If left alone: card-to-code stays text only, which DL-466 lists as 'broken'.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *node*: one thing in a graph: a card, a function, a file.
  - *edge*: a link from one node to another, e.g. card → function.
  - *store / database file*: one file Hylla keeps data in: corpus (your ingested code, docs, papers), board, audit, settings.
  - *corpus*: the graph of everything you ingested: code, docs, papers, libraries.
  - *anchor*: a tiny stand-in node kept in the card's own file. It holds only the far address, like a bookmark.
  - *reader / walker*: code that follows links to show or search the graph.
  - *dangling end*: a link whose far end is not found in the file being read.
- **Q:** A card in a board file points at a function in the corpus file. What is stored?
- **Ruled:** "Their nodes connect across databases by edges" (DL-466 item 1). Broken if "a dependency can only be written as text, not as an edge" (DL-466).
- **Code:**
  - `CorpusRef`: "work.db and the corpus are separate files, so no edge can cross; the ref is a typed address instead" ([lib.rs](crates/hylla-work/src/lib.rs)).
  - Today a card points at corpus nodes through `WorkNode.refs: Vec<CorpusRef>`, stored in the card's content, not as an edge. It is set and read over MCP: `refs` on `hylla_card_create`, `hylla_question_ask` and follow-ups; `CardDto.refs` on `hylla_card_get` (`CorpusRefWire`, [card.rs](crates/hylla-mcp/src/tools/card.rs)). Options a and b replace or wrap this.
  - Readers drop an edge whose far end is not there: `neighbourhood` does `if !present.contains_key(&neighbour) { continue; }` ([neighbourhood.rs](crates/hylla-search/src/analytics/neighbourhood.rs)).
  - SQLite cannot enforce a foreign key across files: "Foreign keys may not cross schema boundaries" ([sqlite.org/foreignkeys](https://www.sqlite.org/foreignkeys.html)).
- **Options:**
  - **a** A direct link from the card to the code's id in the other file. A medium to large job. Every piece of code that reads links must first learn "this end is in another file"; until then the link silently disappears from view. → changes [F3](#f3), [F5](#f5), [F8](#f8), [P5](#p5), [B3](#b3), [B10](#b10), [B12](#b12), [T7](#t7), [U1](#u1)
    - *Means:* The board file stores a link whose far end is parse_x's id, even though parse_x is in another file.
    - *Costs:* A medium to large job. Every reader must learn 'this end lives elsewhere'. Today the walker skips any link whose far end it cannot find, without counting it, so until every reader is fixed the card's link silently vanishes from views.
    - *Opens or blocks:* Matches 'connect by edges' most literally. Blocks safe use until a sweep of every reader is done. Also changes how comments on code (F8), resources (P5), the board graph view (B12) and audit links (U1) are built.
  - **b** A small bookmark node (anchor) in the card's own file holds the code's address; the card's real link points at the anchor. A medium job. Every link reader works today; Hylla jumps into the other file only when you ask.
    - *Means:* The board file gets a small anchor node 'parse_x in bage@main'. The card links to the anchor with a real edge. Opening the anchor jumps into the corpus file when you ask.
    - *Costs:* Medium job. One anchor per target per file. Every reader works today, because both ends of the link are in one file.
    - *Opens or blocks:* Opens the board graph view, comments on code (F8), resource links (P5) and audit links on the same mechanism. The hop into the other file happens only on request, so the walker (F5) needs a 'cross into the far file' step later.
  - **t-yes** The anchor also keeps a last-seen title.
    - *Means:* Question 2. The anchor also remembers parse_x's name as last seen. If parse_x is deleted or its record pruned, the card still shows 'parse_x (gone)', not a raw address.
    - *Costs:* One extra text field, refreshed on every good read. It is a display hint, never treated as the truth.
    - *Opens or blocks:* Makes F2's promise 'you never see a raw address' possible. Never shown when the target is outside your reach (a title can leak content).
  - **t-no** The anchor holds the address only, no title.
    - *Means:* Question 2. If parse_x is deleted, pruned or unreadable, the card can show only its raw address.
    - *Costs:* None.
    - *Opens or blocks:* F2's promise 'you never see a raw address' has to go. This was Person's first view: the anchor holds no name or content.
- **Debaters:** Foundation chose a, switched to b on finding the silent drop. Path: b. Person: b, anchor holds no name or content. Now agreed.
- **Best practice:** Jira remote links and Azure DevOps artifact links use the same pattern: a stable far id plus a relationship ([Jira remote links](https://developer.atlassian.com/server/jira/platform/using-fields-in-remote-issue-links/), [Azure link types](https://learn.microsoft.com/en-us/azure/devops/boards/queries/link-type-reference)). **It differs on one point:** Jira also stores the far object's title, and shows a resolved one struck through. Without a stored title, a gone, pruned or unreadable target can only show a raw address, which [F2](#f2) says never happens.
- **Rec: b + t-yes.** The board file holds a small anchor node with the code's address, and the card's real link points at it. The anchor also keeps the code's last-seen title, shown only as a hint.
  - *Why:* b. Its links never silently vanish, because every reader already works on links inside one file. Jira and Azure DevOps link to outside things the same way: a stable far id plus a relationship. Jira also stores the far title, which is why the Rec adds the last-seen title. Who argued what: Foundation first chose a, then switched to b when it found the silent drop in today's walker; Path and Person chose b. All three agree now.
  - one anchor for each linked thing, in each file; anchors are not embedded for search;
  - the name shown is read fresh from the code each time it can be;
  - the anchor also keeps the last name it saw, updated on every good read; it is a hint, never the truth;
  - the hint is shown with "gone" or "pruned"; it is never shown when you may not see the target, because a name can give away content;
  - it is only for display, not a second copy of the code (DL-348 item 7).
- **Needs you:**
  - does an edge to a local anchor count as "connect across databases by edges"?
  - is the last-seen title OK? If not, F2's "never a raw address" line goes.
- **Would change it:** you read DL-466 item 1 as a direct edge; then a is owed, with a sweep of every reader.
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** Only you can say: (1) does 'edge to a local anchor' count as 'connect across databases by edges' in DL-466? (2) is the last-seen title OK? Job sizes are given only as medium and medium to large; no time estimate exists.
- **Card:** `251f7ce2` (now DL-466).
- **Unblocks:** Wave 2, the one data step: anchors in the board file, so a card can link to code and papers.
- **Shapes:** [F3](#f3), [F5](#f5), [F8](#f8), [P5](#p5), [B3](#b3), [B4](#b4), [B12](#b12), [B18](#b18), [T7](#t7), [U1](#u1), [F9](#f9)

<a id="f2"></a>
### F2 · The address, and which file holds what

- **In short:** What is asked: should a link's address name the thing (artifact@branch/path) with a settings table saying which file holds it, and may a card point at a paper not yet ingested (c) or not (d)?
  - **Answered 2026-10-30 (DL-752 items 4 and 7): b + c.**
  - b: the address names the thing, never the file. Users choose database shards and separate stores. Content links across stores without copying. A target's identity and its version, git, snapshot and window information survive store placement.
  - c: a paper not yet ingested is linked by its address or path, shown as not ingested, and ingested later by core on request.
  - Every link needs an address for the thing it points at.
  - Example: the card's anchor must say 'function parse_x, in the bage code, on branch main'.
  - Hylla must also know which file holds that thing (the corpus file? a board file? an audit file?).
  - The question: what does the address look like, and where is 'which file holds what' written down?
  - A second question: can a card point at a paper you have not ingested yet?
  - Why it matters: every cross-file link (F1, F3, P5, B1, B4, U2) uses this address.
  - If left alone: each feature invents its own address form.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *artifact*: one thing you ingested into Hylla, e.g. the bage repo or a folder of papers.
  - *branch*: a git branch, e.g. main. One artifact can be ingested on several branches.
  - *path id*: a node's address inside its artifact, e.g. bage@main/src/parse.rs/parse_x. Today's code already builds ids this way.
  - *pin*: an optional 'this exact version' added to an address.
  - *snapshot*: the count of ingests so far; one way to name a version.
  - *ingest*: reading something (code, papers) into Hylla's graph.
  - *store registry*: a small table in settings.db saying 'artifact X lives in file Y'.
  - *DL-301 clause*: an older ruling: ids need to be unique only inside one project, the project name making them unique overall.
- **Q:** How does an anchor name its target, and how is the file found?
- **Ruled:** Identity is `(artifact_id, branch)` (HYLLA §1). A path id is relative to the artifact root (DL-348 item 4). RM10 (c): the partition key "must be the `(artifact_id, branch)` pair" ([DEFERRED](docs/DEFERRED.md) RM10). DL-301 wanted ids absolute "only WITHIN a project". DEPENDS ON may point at "a set of papers to review, research" (DL-467 item 2).
  - New, DL-538: a call out of the artifact is stored machine-free as package, version and path inside the package, e.g. `crate:itoa@1.0.18/src/lib.rs` or `std@1.99.0/core/src/fmt/mod.rs`. Never an absolute path; two machines store the same bytes. Read with DL-484 (an outside target keeps the id it would get if ingested). Option b's address must use this form for outside libraries.
- **Code:**
  - Node id form: `NodeIdBuilder` in [ids.rs](crates/hylla-model/src/ids.rs), rooted at `<artifact_id>@<branch>`, segments joined by `/`.
  - The board artifact is compiled twice: `WORK_ARTIFACT_ID = "hylla.work"` in [lib.rs](crates/hylla-work/src/lib.rs) and [work_board.rs](crates/hylla-fe-api/src/work_board.rs).
- **Options:**
  - **a** The address names the file that holds the thing, by the file's own id (db_uuid). Splitting or restoring a file breaks every link to it. → changes [B1](#b1), [B16](#b16)
    - *Means:* The address says 'file 7f3…, node parse_x'.
    - *Costs:* Splitting a file, or restoring one from backup, breaks every link to it.
    - *Opens or blocks:* Blocks one board file per project (B1) and moving a card to another project (B16) without rewriting links.
  - **b** The address names the thing, not the file: the thing you ingested, its branch, then the path inside it, e.g. bage@main/src/parse.rs/parse_x (artifact@branch/path). It may add a pin to one exact version: today the ingest count plus the git commit, later a version id ([F4](#f4)). Boards and audit logs get names that cannot clash with code names, e.g. board:<project id>, audit:<project id>, board:system. A small table in settings.db (stores) says which file holds each thing; each file holds one row with its own id and what kind of file it is.
    - *Means:* The address names the thing, never the file: bage@main/src/parse.rs/parse_x. Boards and audit logs get their own artifact names, e.g. board:<project id>, audit:<project id>, board:system. A 'stores' table in settings.db maps each artifact to its file.
    - *Costs:* A new small table in settings.db, plus one id row inside each file. Needs you to write a new ruling replacing DL-301's 'ids unique only within a project', because these addresses are unique across all of Hylla.
    - *Opens or blocks:* Files can be split, moved or restored without breaking links. Every cross-file decision (F1, F3, P5, B1, B4, U2) uses this one form.
  - **c** (on top of b) Something not yet read into Hylla, such as a paper, is linked by its web address or file path and marked "not ingested". When you ingest it later, the link is pointed at its real Hylla address. → changes [F3](#f3), [P5](#p5)
    - *Means:* A paper you have not ingested is linked by its URL or file path, marked 'not ingested'. When you ingest it later, the link is re-pointed to its real address.
    - *Costs:* A second address kind and a re-point step at ingest.
    - *Opens or blocks:* Keeps DL-467 item 2 as ruled: a card can rely on 'a set of papers to review' before they are in Hylla. Adds a 'not ingested' state to F3. Changes how resources (P5) are listed.
  - **d** (instead of c) A paper or other resource must be read into Hylla (ingested) before a card can rely on it. This narrows DL-467 item 2's "set of papers to review", so it needs you. → changes [B4](#b4), [P5](#p5)
    - *Means:* You cannot link a card to a paper until the paper is ingested.
    - *Costs:* Simpler: one address kind only.
    - *Opens or blocks:* Narrows your ruling DL-467 item 2 ('papers to review'), so only you can choose it. Changes B4 (what a link may point at) and P5 (resources).
- **Debaters:** Foundation: b. Path: had project fields, switched to b. Person: had a, switched to b. Agreed. c and d are new in the correction pass.
- **Best practice:** b has the shape of Automerge's `automerge:<docId>[/path][#heads]` ([automerge.org](https://automerge.org/docs/tutorial/load_by_url/)). Azure DevOps keeps separate link kinds for its own objects and for anything outside: "To link work items to objects outside Azure DevOps, use a hyperlink" ([Azure link types](https://learn.microsoft.com/en-us/azure/devops/boards/queries/link-type-reference)). That supports c.
- **Rec: b + c.** b: a link's address names the thing, e.g. bage@main/src/parse.rs/parse_x, with an optional pin to one version; a small table in settings.db says which file holds it. c: a paper you have not ingested yet is linked by its web address or file path, marked 'not ingested', and re-pointed when you ingest it. On screen you never see the raw address, only the project's colour mark, its name and the thing's title, e.g. '● hylla › parse_x'.
  - *Why:* b + c. b names the thing, not the file, so splits and restores never break links. Automerge uses the same shape (document id, path, optional version). c keeps your 'papers to review' ruling intact; Azure DevOps also links to outside things by plain hyperlink. Debaters: Foundation chose b; Path and Person started elsewhere and moved to b. c and d were added in the correction pass.
  - Also part of b: the same address can be typed as text, hylla://…, so a card's Markdown text can hold a link (DL-464). What such a typed link stores is B6's question ([B6](#b6)).
- **Needs you:** nothing more here.
- **Your answer:** b + c (DL-752). 2026-10-30 (card q-code-changes-projects-share-2026-10-30), your words: "we shard dbs more than copy. but things can be separate by design as a user choice. hylla-org will shard and use multiple dbs to create concept connections to many corpuses. users can do that locally as they want. they do NOT need to copy to do it!"
  - Users choose database shards and separate stores.
  - Content can be linked across stores without copying it.
  - Logical target identity and its version, git, snapshot and window information survive store placement.
  - Cross-corpus concept connections must work across shards, locally as well as in the organization design.
  - b is chosen: the address names the thing, never the file. Versions, git hashes, snapshots and window ends make cross-store links straightforward.
  - Question 6, papers not yet ingested, your answer: "the device hosting Hylla core (desktop or a server) does all parsing and ingest; phones, iPads and laptops are remote and send it a link or a file. Core ingests exactly the version it was given and never fetches another unless asked. A file the user sends is trusted by default (sending implies trust); a web fetch asks 'do you trust this source?' first. A setting can make Hylla distrust remote sends and always ask. Virus scan and further checks: post-MVP, on the DECIDE before release card, item 11."
  - c is chosen: such a paper is linked by its address or path, shown as not ingested, and ingested later by core on request.
  - d is declined; DL-467 item 2 ('papers to review') stays as ruled.
- **Missing to decide:** nothing for you. DL-752 records this answer. Not designed: how a 'not ingested' link is checked or kept fresh, and the "always ask" setting for remote sends. Virus scan and further checks: DECIDE before release card, item 11.
- **Card:** none (new).
- **Unblocks:** Wave 1, Rust lane A: the table of which file holds what. Every Wave 2 link is built on it.
- **Note:** two more address kinds are coming: a per-branch or per-copy store (DL-322, [F10](#f10) item 5) and an outside-tracker id such as `github:owner/repo#12` ([B18](#b18)).
- **Shapes:** [F1](#f1), [F3](#f3), [P5](#p5), [B1](#b1), [B2](#b2), [B4](#b4), [B6](#b6), [U2](#u2), [P1](#p1)

<a id="f3"></a>
### F3 · When the target changes

- **In short:** Answered 2026-10-30 (card q-code-changes-projects-share-2026-10-30). A board card is a work order. Code and other corpus items are not cards. A link from a card to code opens the current code, marks a change since the link was made, and offers the earlier version, like git. A change to linked code never versions an unchanged card. History, of code and of cards, is always visible to the person and to agents.
  - A card relies on a function. Later the function changes, is renamed, or is deleted.
  - Example: card 'speed up parse' relies on parse_x. Someone edits parse_x. Next week it is renamed parse_input.
  - The card's link opens today's parse_x, marked "changed since linked", with a way to open the version that was linked.
  - The card itself is unchanged. Only the code's own history records the edit.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *follow*: the link always shows the current version of the target.
  - *pin*: the link always shows the version that existed when it was made.
  - *version id (UUID)*: a unique id for one version of a thing. A new version gets a new one (DL-217).
  - *anchor*: the card's end of a link into code (under the F1 Rec, a small node holding the code's address). Under 1c it keeps the version the link saw.
  - *renamed-to edge*: a link the code ingest already writes when a function is renamed, from old name to new.
  - *moved-to edge*: the planned link from a card's old place to its new one when it moves to another project (B16).
  - *made link*: a link from a finished card to what was actually built.
  - *content-node version*: DL-666 item 1 ties it to the node's own content, not a dependency change alone. DL-669 item 2 closes and reopens edges whose endpoint re-versions. Summary-context history remains in F11's design.
  - *refutation flags and bubbles*: your rule that a change is marked and shown upward, never forcing a recompute.
  - *resolver*: the code that looks up what a link points at, each time the link is shown.
  - *pruned*: the target's detail was deleted by the rule that keeps old audit rows only for a set time (U5); the link itself stays.
  - *deny floor*: the limits an agent ran under: what it was refused and allowed.
- **Q:** A card depends on a function that later changes. What does the link show?
- **Ruled:** "Refutation FLAGS and BUBBLES … it NEVER force-recomputes" (HYLLA §1). Content nodes re-version only when their own content changes (DL-666 item 1); endpoint edges close and reopen (DL-669 item 2). A card is a work order, not a corpus node: it gets a new version only when the card itself is edited (developer, 2026-10-30).
- **Ruled since:** DL-595 items 5–6 (a card Info fold with its version uuid; a uuid column on every corpus and work row).
- **Options:**
  - **1a** Always show the code as it is now.
    - *Means:* The card always shows parse_x as it is today.
    - *Costs:* Cheapest.
    - *Opens or blocks:* You never learn the code changed under the card.
  - **1b** Always show the code as it was when you linked it. → changes [B16](#b16)
    - *Means:* The card always shows parse_x as it was when you linked it.
    - *Costs:* Needs a version stored on every link.
    - *Opens or blocks:* You see old code and may not notice it moved on. It also changes moving a card to another project (B16): the plan there is that old links follow the card to its new place, and a pinned link would stay on the archived old card instead.
  - **1c** Show the code as it is now and flag any change since you linked it.
    - *Means:* The card shows today's parse_x, with a mark when it differs from what you linked: gone · changed since linked · renamed to X · moved to another project · pruned · outside your reach · not ingested (F2 c, chosen 2026-10-30). Before saying 'gone', Hylla follows renamed-to and moved-to links. The stored link is never rewritten.
    - *Costs:* A version kept on each anchor, plus a compare on read.
    - *Opens or blocks:* Matches your 'flags and bubbles, never recomputes' rule. Exception: 'made' links and audit links pin the version, because a log describes the past.
- **Debaters:** all three chose 1c for DEPENDS ON and plans; `made` pins.
- **Answered: 1c, plus "the option to see old, just like git".** The card shows the code as it is now, with a mark when it changed since you linked it, and an action to open the linked version. Made links and audit links stay on the version they saw.
  - *Why:* All three debaters chose it for relies-on and plans links. A log must describe the past, so 'made' and audit links pin (W3C PROV, a standard for recording where things came from, treats used things as fixed at that time). Hylla's audit already stores the resolved rule, not just a pointer.
  - States shown on the anchor: gone · changed since linked · renamed to X · moved to ● project · pruned · outside your reach · not ingested ([F2](#f2) c, chosen 2026-10-30).
  - "planned" applies to plans links only ([B6](#b6)), never to DEPENDS ON: its target must exist (DL-467 item 2).
  - Before saying "gone", the code that looks up a link's target (the resolver) follows the links that record a rename (renamed-to, in the code graph, [edge.rs](crates/hylla-model/src/edge.rs)) and a move to another project (moved-to, on the board, [B16](#b16)). This also covers a BLOCKED BY whose blocker moved.
  - A link is never rewritten.
  - Made links and every link out of an audit log stay on the version they saw (they pin it): today the ingest count plus the git commit, later a version id ([F4](#f4)). A log describes the past: in W3C PROV, a standard for recording where things came from, a used thing has "fixed aspects" and each use carries a time ([PROV-O](https://www.w3.org/TR/prov-o/)).
  - Hylla's audit log already works this way for an agent's limits (its deny floor): each run stores the full limits as they were when it ran, not a pointer to a rule you could later edit. In the code that is the run record's `applied_deny_json` field: "The RESOLVED declaration, never the reference alone" ([model.rs](crates/hylla-audit/src/model.rs)).
  - A change to linked code never versions an unchanged card: code and cards keep separate histories, and both stay visible.
- **Needs you:** nothing.
- **Your answer so far:** "current, but the option to see old. just like git!" and "the user, and agent and so on should always be able to see the history" (2026-10-30). A board card is a work order; code is not a card.
- **Missing to decide:** nothing. Content-node versioning is settled by DL-666/669.
- **Card:** none (new).
- **Unblocks:** Wave 2, the one data step: what a card's link shows when the code changes, and the version-id rule for cards.
- **Shapes:** [B6](#b6), [B12](#b12), [B16](#b16), [U1](#u1), [P10](#p10), [B4](#b4), [F9](#f9)

<a id="f4"></a>
### F4 · DL-217 UUID columns: when

- **In short:** What is asked: when do we add the missing version-id columns, and must today's code summaries survive the planned full re-ingest?
  - You ruled every node and link has two ids: an address and a version id (DL-217).
  - Today code nodes and links have no version-id column. Cards hide theirs inside their stored data. Board links have none.
  - Question 1 (cards 1a, 1b, 1c): when do we add the missing columns?
  - Each change to how data is laid out means one hand-run, backed-up step on your real data (DL-445). Fewer steps = less risk.
  - Question 2 (cards 2a, 2b): the Rec adds the code columns during the full re-ingest for the doc-comment fix (D3, also called board Q21). When DL-217 was ruled, a full ingest wiped every code summary to empty. That was measured then and not checked since. Must your summaries survive that re-ingest?
  - Question 2, note first: D3 changes every function that has a doc comment, because it now owns that comment. Your rule DL-348 item 3 then re-summarises that function and everything above it, either way. This question is only about the parts D3 does not touch.
  - Rec: 1a + 2a.
- **Words used:**
  - *version id (UUID):* a unique id for one version of a thing. A new version gets a new one.
  - *column:* one field in a database table.
  - *data step:* a one-time, hand-run change to your real data, copied aside and compared first (DL-445).
  - *the push / Wave 2:* the one planned change to how boards are stored (DL-438 item 6).
  - *D3 = board Q21:* the bage fix for which function owns the comment above it. After it, all code is ingested again once. The build order puts it after dogfood.
  - *summary:* the short text an agent writes for each function. Search and agents use it.
  - *dogfood:* using Hylla to build Hylla, daily.
- **Q:** Corpus nodes and edges have no `uuid` column. Work node UUIDs ride in content JSON; work edges have no UUID at all. When do the columns land?
- **Ruled:** "TWO IDs on EVERY node AND EVERY edge" (HYLLA §1, DL-217). Every schema change brings a hand-run, backed-up step for your data (DL-445 item 4). Ruled: DL-595 item 6 (code-graph and work nodes and edges carry a uuid column per version row; the work half is unverified).
- **Code:**
  - The corpus schema has no uuid anywhere, nodes or edges (`SCHEMA_SQL`, [schema.rs](crates/hylla-storage-sqlite/src/schema.rs)).
  - Work node UUIDs ride in the content: `Payload` "Author and uuid ride in the row's content because the storage row has no columns for them" ([lib.rs](crates/hylla-work/src/lib.rs)).
  - Work edges carry no UUID: the `Edge` built by `WorkGraph::edge` has no uuid field.
- **Options:**
  - **1a** Cards and board links get the column in the one planned change to your board data; code gets it when all code is read in again for the doc-comment fix ([D3](#d3), board Q21). No extra step on your data.
    - *Means:* Board cards and links get the column in the one board data step. Code gets it at the D3 re-ingest.
    - *Costs:* No extra step on your cards.
    - *Opens or blocks:* Cards get version ids in time for F3. Code version ids wait until after dogfood.
  - **1b** In a separate step after the one planned board change (the push), before cards link to code. Costs a second data step on your cards.
    - *Means:* A separate step after the push, before cards link to code.
    - *Costs:* A second data step on your cards.
    - *Opens or blocks:* Does not wait for D3.
  - **1c** After dogfood, once you use Hylla daily to build Hylla. Costs a second data step on your cards.
    - *Means:* After dogfood, once Hylla is in daily use.
    - *Costs:* A second data step on your cards.
    - *Opens or blocks:* F3's 'changed since linked' has no version id to compare until then.
  - **2a** Yes: summaries D3 does not touch must survive the re-ingest.
    - *Means:* Before D3, ingest learns to keep a summary where neither the function nor anything below it changed. This is the same rule you set for merging GDD work (HYLLA §1).
    - *Costs:* That carry-over must be built and proven for a full ingest first. D3 waits for it.
    - *Opens or blocks:* Only the functions D3 changes, and what sits above them, are summarised again.
  - **2b** No: every code summary can be written again after D3.
    - *Means:* After D3, agents write every code summary again, from scratch.
    - *Costs:* Agent time and model cost for the whole corpus. The plan has no cost figure for this.
    - *Opens or blocks:* D3 is not held up.
- **Debaters:** Question 1: Foundation 1a. Path 1c, accepts the second step. Person 1b. Split. Question 2: not argued.
- **Rec: 1a + 2a.** Add version ids to cards and board links in the one planned board data change, and to code when all code is read in again for the doc-comment fix (D3); keep every code summary that fix does not touch.
  - *Why:* 1a needs only one data step on your cards (DL-438 item 6). 2a: the rule matches how a GDD merge re-summarises only what changed and what sits above it (DL-474). A GDD merge no longer runs ingest, so the carry-over inside a full ingest is extra work for D3, unless it can reuse that GDD step. It saves writing the whole corpus again. D3 already comes after dogfood, so the wait costs little. Question 2 does not change question 1.
- **Needs you:** question 2, must your current code summaries survive the board Q21 re-ingest? Not proven they do.
- **Would change it:** the re-ingest is far off; then 1b. If the carry-over inside ingest proves costly to build, then 2b.
- **Your answer so far:** Question 2 is answered **2a** by DL-485 item 5: "Re-ingest is always incremental: only what changed is re-done; history is never thrown away." Question 1 still needs you.
- **Missing to decide:** Whether a full ingest still wipes summaries today. A probe can tell, and none has been run. Separately: if code version ids after dogfood is too late for you, the Rec becomes 1b. New since: the GDD copy plan (card c251b115) schedules the code version-id columns and the DL-219 rename as a GDD lane before dogfood, which is earlier than 1a's "at the D3 re-ingest". That is a plan, not a ruling. New since this box was written: DL-474 and DL-477 (a GDD merge is a fast-forward that promotes the copy's graph and never re-ingests), so the 2a Why no longer leans on GDD needing the ingest carry-over; whether the GDD step can be reused for D3 is not checked.
- **Card:** none (new).
- **Unblocks:** Wave 2, the one data step: version-id columns on cards and board links. Code gets them at the D3 re-read, after dogfood.
- **Depends on:** [Q2](#q2) — the version-id columns land in the one data step on Q2's single UUID maker and migration ladder.
- **Shapes:** [F3](#f3)

<a id="f5"></a>
### F5 · One walker

- **In short:** What is asked: should every graph screen use one walker, made by extending today's 'neighbourhood' code so it counts the links it cannot follow, instead of skipping them silently?
  - Many screens follow links step by step: the board graph, the decision chain, search.
  - You ruled they all use the same walker (DL-336 item 1).
  - Example: from card 'ship sharing', walk 3 steps: its sub-cards, what they rely on, the files involved.
  - Today's walker (called neighbourhood) already takes many start points and reports when it hits its limits.
  - But when a link's far end is missing, it skips it and counts nothing. You never learn something was left out.
  - That breaks your NO SILENT CAPS rule today.
  - The question: extend this walker, build a new one, or wait?
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *walker / traversal*: code that starts at a node and follows links outward, step by step.
  - *hop*: one step along one link.
  - *reach*: what the asking person or agent may see: their own level and below (DL-438).
  - *unresolved end*: a link whose far node could not be found.
  - *set-based*: the database answers for many start points in one request, not one at a time; your RM10 says the storage layer must do this.
  - *far hop*: following an anchor (F1) into another file.
- **Q:** One traversal for every graph surface, or one per surface?
- **Ruled:** "SAME traversal" (DL-336 item 1). RM10 (a): the storage trait "must express traversal as a SET-BASED/k-hop operation" — "a defect if violated now" ([DEFERRED](docs/DEFERRED.md)).
- **Code:** `EdgeQuery.from: Option<NodeId>`, one start only ([query.rs](crates/hylla-model/src/query.rs)). `neighbourhood` already takes many starts and reports `Truncation` and `missing_starts`, but drops dangling ends uncounted ([neighbourhood.rs](crates/hylla-search/src/analytics/neighbourhood.rs)).
- **Options:** **a** grow today's walker (neighbourhood): check what the asker may see at every step; cross from an anchor into the other file only when asked; count and name every link end it cannot find, instead of skipping it silently; and make the storage code answer for many start points in one request, now · **b** write a second, new walker · **c** do no walker work for now.
  - **c** → changes [B12](#b12), [B13](#b13), [B15](#b15)
  - *Means (a):* Check reach at every step. Cross into another file only when asked. Count and name every end it cannot find. Make the storage layer answer many start points at once.
  - *Costs (a):* Builds on code that works; the far-file step comes later with the board graph view (B12).
  - *Opens or blocks (a):* Fixes the silent skip now. One walker for every screen, as ruled.
  - *Means (b):* Write a second walker for board and cross-file use.
  - *Costs (b):* Two walkers until the old one is retired; the file gives no estimate.
  - *Opens or blocks (b):* Two walkers break 'SAME traversal' (DL-336 item 1) while both exist. No debater chose it.
  - *Means (c):* No walker work now.
  - *Costs (c):* Nothing now.
  - *Opens or blocks (c):* Delays the board graph view (B12), the decision chain (B13) and board search (B15). The silent skip stays.
- **Debaters:** Foundation: a. Path: change the storage code's shape now, the step into the other file later. Person: cross only when asked. Agree on a; differ on when the step into the other file lands.
- **Rec: a**: grow today's walker, with the step into the other file built together with the board graph view ([B12](#b12)). Today the walker skips missing link ends without counting them, which breaks your NO SILENT CAPS rule: make a card to fix that now.
  - *Why:* a: it uses what already works and fixes a silent-skip defect that exists today; card the fix now. Debaters agree on a. They differ on timing: Path wants the storage change now and the far-file step later; Person wants the far step only on request. The Rec lands the far step with the board graph view.
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** None.
- **Card:** none (new).
- **Unblocks:** Wave 1, Rust lane A: one walk from many start points at once. Its step into other files comes with B12 in Wave 3.
- **Depends on:** [F6](#f6) — F6 b changes this box: a declared link kind must tell the walker what it means.
- **Note:** B3 a1 and B10 2a (both Wave 2) need the cross-file hop this Rec puts in Wave 3; see Build order.
- **Shapes:** [B12](#b12), [B13](#b13), [B15](#b15), [B3](#b3)

<a id="f6"></a>
### F6 · Edge kinds: fixed or declared

- **In short:** What is asked: can you add new link kinds, or only new card kinds (link kinds stay fixed)?
  - Board links come in kinds: blocked by (a wait), relies on (name open), plans, made.
  - The question: can you invent new link kinds, or only new card kinds?
  - Example: you want 'card A tests card B'. Is 'tests' a new link kind, or a card of kind 'test' using an existing link?
  - Your rules: how the graph is built is Hylla's own and fixed (DL-402 item 2). But columns and event names are open lists you add to (DL-312).
  - Why it matters: the blocker check, the walker and the decision chain each need every link kind to mean exactly one thing.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *link kind / edge kind*: the type of a link, e.g. 'blocked by'.
  - *card kind*: the type of a card, e.g. task, decision, question. Already yours to declare (DL-452, DL-312).
  - *declared*: you write it in settings; Hylla checks and enforces it.
  - *registry*: an open list you can add entries to.
- **Q:** May users add new board edge kinds?
- **Ruled:** "graph construction … is Hylla's own" (DL-402 item 2). Open registries for columns and event names (DL-312).
- **Code:** `DEPENDENCY_VERBS` is a named verb set, "Named rather than taken family-wide" ([edge.rs](crates/hylla-model/src/edge.rs)).
- **Options:** **a** Hylla's link kinds stay fixed; you add card kinds · **b** you add your own link kinds in settings (a declared list, or registry).
  - **b** → changes [B3](#b3), [F5](#f5), [B13](#b13)
  - *Means (a):* Hylla ships the link kinds. You add card kinds. 'A tests B' = a 'test' card that relies on B.
  - *Costs (a):* Nothing new to build.
  - *Opens or blocks (a):* Each link kind keeps one meaning. Later, the fixed kinds can become the first entries of a registry if you want one.
  - *Means (b):* You add 'tests' as a link kind in settings.
  - *Costs (b):* A registry, plus a way to tell the blocker check, the walker and the chain what each new kind means.
  - *Opens or blocks (b):* Changes BLOCKED BY rules (B3), the walker (F5) and the decision chain (B13). Risks two kinds meaning one thing: the Tillsyn mistake you named in DL-467.
- **Debaters:** All three: a. Path asks you.
- **Best practice agrees:** Azure DevOps system link types are not editable; custom link types exist on-premises only ([Azure link types](https://learn.microsoft.com/en-us/azure/devops/boards/queries/link-type-reference)). Jira teams that add custom types end up with "blocks" and "depends on" meaning one thing (secondary source: [ones.com](https://ones.com/blog/jira-linked-issues-options-when-to-use-each-link-type/)).
- **Rec: a.** Hylla's link kinds stay fixed; you add card kinds. The blocker check, the walker and the decision chain each need every link kind to mean one thing. A new kind of relation = an existing link kind plus a card kind you declare.
  - *Why:* a. Azure DevOps does not let users edit its built-in link kinds. Jira teams that add their own end up with 'blocks' and 'depends on' meaning the same thing. All three debaters chose a; Path asks you to confirm.
- **Would change it:** you want user edge kinds; then fixed kinds become the seeds of a registry.
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** None.
- **Card:** none (new).
- **Unblocks:** Wave 2, the one data step: which link kinds the board stores.
- **Shapes:** [B3](#b3), [F5](#f5)

<a id="f7"></a>
### F7 · Do code ids survive a re-parse?

- **In short:** What is asked: should we test now whether a function keeps its id when its file is read again, before cards link to functions?
  - Cards will link straight to functions. That works only if a function keeps its id when its file is read again.
  - Example: a card links to parse_x. You edit the comment above parse_x and re-ingest. Is it still parse_x, or does the id change and the card's link break?
  - Today a function's id comes from its name. A hidden fingerprint of its text helps Hylla recognise it next time.
  - The doc-comment fix (D3, also called board Q21) changes which function owns a comment, so many fingerprints change at once.
  - If the fingerprint misses, Hylla falls back to guessing by position or by rename, and the id could change.
  - **Built (partly tested):**
    - declarations keep their first id across renames;
    - an unchanged re-ingest keeps the graph identical (done card 0e6bb556);
    - a function keeps its first id across any number of renames; so do Markdown headings (card 0e6bb556).
  - Still owed: the probe after the doc-comment change (D3), at the bage pin in Cargo.toml.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *re-ingest:* reading the code into Hylla again after it changed.
  - *slug:* the name part of a function's id, e.g. parse_x.
  - *primary unit id:* the one id a function (or other code unit) is known by, built from its slug. Cards link to this id. The fingerprint is a separate helper, not this id.
  - *fingerprint (content anchor, region hash):* a short code computed from a function's text, so Hylla can recognise it next time.
  - *guessing by position (ordinal):* 'the 3rd function in this file'.
  - *probe:* a small test run to find out what really happens.
  - *bage:* our own code parser package. We fix its bugs ourselves (DL-307).
  - *Wave 1 / Wave 2:* build-order steps: foundations, then the one board data step.
- **Q:** A unit's id is slug-based. A separate content-anchor row (`#content:…:<region_hash>:<n>`) is how a re-ingest recognises the unit and keeps its slug. If board Q21 changes which unit owns a doc comment, the region hash changes, the content match misses, and the slug falls back to the ordinal or rename path. A slug that changes there breaks card links.
- **Code:**
  - The primary id is built from `stable_slug` (`ids::build_id(artifact, &own_segments)`); the hash-bearing ids are separate anchor rows (`content_anchor_id`, `anchor_node`) in [code.rs](crates/hylla-ingest/src/builder/code.rs).
  - Example anchor id in tests: `#content:src/a.rs/function_item:ef46db3751d8e999:0` ([scope.rs](crates/hylla-model/src/scope.rs)).
- **Options:**
  - **a** test now, and again after the doc-comment fix (D3).
    - *Means (a, Rec):* Re-read a changed file on today's bage and check ids hold. Run it again with D3.
    - *Costs:* A small test.
    - *Opens or blocks:* If ids hold, cards may link to functions from Wave 2 (B4). If they move, bage is fixed so they hold.
  - **b** test only after the doc-comment fix (D3).
    - *Means:* Wait for the doc-comment fix, then test.
    - *Costs:* Nothing now.
    - *Opens or blocks:* Until then, cards can link only to files, which narrows your DL-467 item 2 for a time. Needs your yes.
  - **c** no test; assume ids hold.
    - *Means:* Assume ids hold.
    - *Costs:* Nothing.
    - *Opens or blocks:* Card links could break silently on the next re-ingest. Breaks 'a guarantee nobody watched fail is not proven' (HYLLA §3).
- **Debaters:** Foundation raised it; Path and Person adopted it.
- **Rec: a.** A small test that reads a changed file in again and checks each function keeps its own id (its primary unit id). Run it now on today's bage (Wave 1), so DEPENDS ON can link to functions in Wave 2 ([B4](#b4)); run it again with [D3](#d3). If ids move, bage is fixed so they hold (DL-307). **not proven** either way.
  - *Why:* a is cheap, and card-to-code links (B4, Wave 2) rest on the answer. Foundation raised it; Path and Person adopted it.
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** None. Object only if you do not want the probe.
- **Card:** `9e62a1a8` (board Q21).
- **Unblocks:** Wave 1, Rust lane A: the id test on today's bage. If ids hold, cards may link to functions in Wave 2.
- **Shapes:** [B4](#b4), [B12](#b12), [F8](#f8)

<a id="f8"></a>
### F8 · Comments on any node

- **In short:** What is asked: where is a comment on a piece of code stored: as a board comment linked to an anchor, in the code graph (forbidden), or as a text-only address?
  - Rec: a. Store it as a board comment linked to an anchor. A small job once F1 lands.
  - You ruled that anyone with authority at a level can comment on any node, before release (DL-415).
  - Example: you leave 'this is too slow' on the function parse_x.
  - Comments on cards exist. Where a comment on a piece of code is stored is still open (DL-415).
  - Rule: no work data in the code graph (DL-336 item 3, SPEC INV-213), so the comment cannot sit in the corpus file.
  - If left alone: DL-415 is unmet at release.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *work data*: cards, comments, runs: our process records, kept apart from your code graph.
  - *on-edge*: a link from the comment to what it is about.
  - *anchor*: the bookmark node from F1 that holds the far address.
- **Q:** Where does a comment on a corpus node live?
- **Ruled:** "where a node comment is stored" is open (DL-415). No work data in the corpus (SPEC INV-213).
- **Options:**
  - **a** a board comment linked to an anchor.
    - *Means (a, Rec):* The comment is stored with work data, with an 'on' link to the anchor for parse_x.
    - *Costs:* A small job once F1 lands.
    - *Opens or blocks:* Reuses F1's mechanism, nothing new. Needs F1 b.
  - **b** store it in the code graph.
    - *Means:* The comment sits beside parse_x in the corpus.
    - *Costs:* Simple to show in the code view.
    - *Opens or blocks:* Forbidden, because no work data may sit in the corpus (DL-336 item 3, SPEC INV-213). An agent searching code would get comments back.
  - **c** keep the address inside the comment's text.
    - *Means:* Like card refs today, the comment holds the address as text, with no link.
    - *Costs:* Works today.
    - *Opens or blocks:* The graph cannot follow it. DL-466 lists text-only links as broken.
- **Debaters:** Foundation and Person: a work comment with an `on` edge to an anchor. Path: silent.
- **Rec: a.** Store it as a board comment linked to an anchor. A small job once [F1](#f1) lands.
  - *Why:* a keeps work data out of the code graph and reuses the F1 anchor. Foundation and Person chose it; Path said nothing.
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** How a comment shows in the code view is not designed. How authority to comment is declared per level is also open (DL-415). DL-415 starts comments on GDD nodes, then every node kind.
- **Card:** none.
- **Unblocks:** Wave 2, the one data step: comments on code, stored as board comments on an anchor. Release needs it (DL-415).
- **Depends on:** [L1](#l1) — authority to comment 'at a level' (DL-415) needs L1's levels; enforcing it is L3, in Wave 3.
- **Depends on:** [F7](#f7) — a comment on code sits on an anchor holding the code's id; if ids move at re-parse, comments on functions break like card links.
- **Depends on:** [U2](#u2) — answered 2026-10-30: users choose shards and separate stores. With one board file per project, the code view opens every project's board that links the node, whichever store holds the node.
- **Depends on:** DL-415 — authority to comment 'at a level' is enforced by reach ([L3](#l3), Wave 3); say who may comment in Wave 2.
- **Shapes:** [B19](#b19)

<a id="f9"></a>
### F9 · A change shows everything it affects: consumers found automatically

- **In short:** Your rule (2026-10-09). When GDD changes a node, Hylla automatically finds every node that consumes it: callers, importers, dependants, up to the artifact. It uses them two ways:
  1. **Summaries:** DL-666 replaces the blanket upward re-summary requirement with a declared validity/contribution decision, whose design remains open in [F11](#f11). DL-667/668 require the full configurable checker policy in MVP: confidence is certainty in its verdict; reuse needs sufficient evidence and a still-valid verdict meeting the declared reuse threshold. Otherwise policy regenerates or escalates; the editable default regenerates. Current summary behaviour remains until that design is ruled and built; a summary propagation stop never stops consumer discovery or testing.
  2. **The agent sees the blast radius:** the agent making the change is shown what it affects, and must update and test the affected code before the change can merge.
- **Why (what happened):** on 2026-10-08 a change to how ingest keeps unchanged rows passed its own crate's tests, but broke two tests in another crate (hylla-enrich) that consumes it. The lane never ran them. The gate caught it a day later. Graphify could have shown that consumer before the lane started.
- **Until Hylla does this:** every lane brief names the consumers of the code it changes (from graphify) and runs their tests.
- **Questions for the session:**
  1. How far does "affected" reach: direct consumers only, or everything above them?
  2. What the agent gets: a list, the consumers' code, their tests?
  3. Does a merge refuse until each affected consumer's tests pass?
- **Rests on:** DL-348 item 3's summary rule, amended by DL-666 item 5 and the configurable checker in DL-667/668; DL-666 item 1's own-content versioning and DL-669 item 2's endpoint-edge windows; DL-489 (GDD edits through Hylla, with language-server edges). Consumer discovery is not a blanket UUID cascade.
- **Unblocks:** GDD merge checks; safer lanes.
- **Depends on:** [F3](#f3) — answered: a code change never versions a card, so no consumer walk into board files is needed.
- **Depends on:** [F11](#f11) — say whether a child F11 keeps out of the top summary (a CI file) still triggers the artifact's re-summary.
- **Depends on:** [F1](#f1) — say whether a card that relies on code through an anchor counts as 'affected'.
- **Shapes:** [F10](#f10), [B13](#b13)

<a id="f10"></a>
### F10 · Every branch and workflow gets its own always-current graph, never updated by trusting an agent

- **In short:** your rule (2026-10-09, card ae8a9cc9). Hylla is built for many workflows in parallel, each on its own branch or copy. Each one must query a graph of **its own** code that is **always current**, updated by the system on every change, never by asking an agent to remember.
- **Why (what happened):** lanes kept missing obvious work and redoing things. A lane left 14 text sizes in place under a "one base size" ruling. Graphify, our stand-in until Hylla dogfoods, depends on hooks and on agents choosing to query it, and we have "fixed" that many times.
- **What we need and want:**
  1. **One graph per branch or copy:** a GDD copy, a lane, a workflow. Each is served at its own endpoint (MCP) that an agent can't point at the wrong one.
  2. **Always current:** every write (an edit, a commit, a merge, a GDD write) updates the graph before the next query. A query against a stale graph refuses loudly; it never answers.
  3. **No trust:** no agent decides when to update. The system proves freshness on each answer (the commit or snapshot it reflects).
  4. **Use is checked:** a workflow's check stage proves the agent queried the graph for consumers and coverage before it edited, and that every place a ruling names was reached.
  5. **Branch-true:** a branch's graph links to its parent's (copy-on-write, DL-322) instead of a full rebuild per copy.
- **Rests on:** DL-322 (GDD on a copy), DL-348 items 3–5 (branch-true ingest; summary propagation amended by DL-666 item 5, checker per DL-667/668), F9 (consumers found automatically), HYLLA §7 (graphify is temporary scaffolding).
- **Ruled:** language servers stay warm for open projects, one per workspace (DL-603). DL-673 supersedes DL-611 item 2 and confirms DL-666: ingest refuses included uncommitted changes; Hylla-ignored or temporarily ignored files do not count. The ingest `allow_dirty` escape hatch is retired on every surface. The distinct GDD permission is assessed separately. Git-tracked changes use git; other inputs use byte comparison. No embedding or summary runs after failed structural ingest. Content embeddings depend on their own input, not dependency-summary context; exact input and complete effective configuration govern vector reuse. Structural relationships and endpoint windows still stay true when content vectors are reused.
- **Separate freshness axes:** structural success, current publication after required content vectors (DL-640), and summary validity are not one completion flag. The summary redesign in [F11](#f11) does not block the immediate structural/content-embedding work (DL-666). Ready work remains bounded and cancellable, with declared backoff on provider, system or language-server pressure.
- **Questions for the session:** how fresh is "current" (before every query, or at a commit)? Where does freshness live (snapshot id on every answer)? Who checks use (the workflow engine, or a definition)?
- **Until Hylla does this:** the graphify research team's recommendations (card ae8a9cc9) go into lanes.py, the hooks and every brief.
- **Unblocks:** safer lanes; GDD merge checks; graphify retirement (HYLLA §7)
- **Depends on:** [U3](#u3) — the engine judges nothing (DL-467 item 4), so 'use is checked' is a declared definition reading audit rows (U1, U7).
- **Depends on:** [P4](#p4) — P4 refuses a branch that was not ingested; this box keeps every branch's graph current, so they are one freshness rule.
- **Depends on:** HYLLA §1, 'the lagom seal plus pinned branch/snapshot args' — that is the endpoint an agent cannot point at the wrong graph; reach itself is [L3](#l3).
- **Shapes:** none

<a id="f11"></a>
### F11 · The top-level summary ("summary of summaries")

- **In short:** summary validity, propagation and contributing context are being designed separately from content embeddings (DL-666). A declared checker returns still valid, update needed or uncertain, with evidence and confidence. Its full policy is configurable in MVP: user-set thresholds and actions, with escalation to an agent, the person or both (DL-667). This is intent, not shipped behaviour.
- **Score and default (DL-668):** confidence is certainty in the stated verdict, never a regeneration-need score. Reuse requires a still-valid verdict, sufficient evidence and confidence meeting the user-declared reuse threshold. Otherwise the user-editable policy decides regeneration or escalation to an agent, the person or both; it may act on verdict and confidence together. The shipped editable default regenerates whenever reuse is not justified. Failed checks or missing evidence never certify freshness. No model or number is chosen; self-reported confidence is not a calibrated guarantee, and fixtures must test false still-valid decisions.
  - Top-level by folder is not top-level by meaning: CI files, Dockerfiles, Makefiles or a magefile in a repo; the copyright page, credits, preface or table of contents in a book.
  - They still need logical places in the graph that work across all languages and messy repos, linked to the code and docs they touch, without spoiling the artifact's summary.
  - **Contribution design remains open:** declared rules and possibly a user-chosen decision model select which children/dependencies feed a container summary. The discussion is not restricted to the uppermost container. Full enrichment but excluded from parent context, embeddings-only, structural-only and ignore are distinct treatments; excluding summary context must not erase graph structure or real dependency links.
  - **Propagation design remains open:** a valid reused summary may stop propagation through that unchanged contribution; other changed inputs to the same ancestor still need consideration. Low confidence, failed checks and missing evidence follow declared policy, with unresolved work visible rather than silently fresh.
  - **External-use context remains open:** LSP-grounded usage evidence, raw docs and model-condensed explanations are different. Caching/condensing needs explicit reconciliation with DL-423's prompt-only docs and DL-534 item 8's no-doc-condensing-model MVP rule. Approving the summary checker alone does not repeal them.
  - **Temporal design remains open:** summary reuse must preserve published content/edge histories, pinned reads and both IDs. Never-published provisional cleanup is distinct from deleting published versions. Every summary still needs its matching embedding (DL-320). Non-code/non-git adaptation follows git-tracked code first (DL-666).
  - The fixtures (code, docs, copyright-free books and papers, DL-586) are how we find out.
- **Rests on:** DL-348 items 2-3 (levels and summary context), amended by DL-666 item 5; checker policy per DL-667 and verdict-confidence/reuse semantics per DL-668; DL-586 (fixtures with books and papers).
- **Ruled since:** DL-590 (fixtures finished in order; the book, papers and scale fixture repos approved).
- **Unblocks:** an artifact summary that is top-level by meaning, not by folder
- **Depends on:** DL-348 item 2 — a node summarises from its IMMEDIATE summaries; a model that picks which children reach the top narrows a ruled requirement only you can change (DL-348 item 11).
- **Note:** [O1](#o1) question 1 ruled out a separate cheap-model pass at MVP for library docs (DL-534 item 8), the nearest precedent.
- **Shapes:** [F9](#f9)

---

<a id="sec-p"></a>
## P · Projects

- **In short:** What is asked: context: section P, what a project is, where its record lives, and what a repo's .hylla/ folder brings in.
  - This section is about projects: what one is, and where Hylla keeps its record.
  - Today a project on the desktop is a 'space', an idea from terax (the app our desktop was forked from). A space is a folder plus its tabs, saved as loose JSON that no Rust code reads.
  - You ruled a project can be a repo, a folder, an artifact, or what you define (DL-419 item 1). You also ruled a repo may carry a .hylla/ folder of shared declarations (DL-465).
  - These 13 questions: where the record lives (P1), what a project can be (P2), sub-projects (P3), which branch each artifact uses (P4), resources (P5), a check on your words (P6), the .hylla/ import (P7, P8), moving this Mac's files out of .hylla/ (P9), moving or deleting a card's files once projects exist (P10), where API keys live and who can read them (P11), which Claude account a project's agents sign in with (P12), and how Hylla routes agent calls (P13).
  - Example: project 'hylla' with sub-project 'hylla/app', linked to the hylla code on main and to the 2024 papers.
  - Read first: P1, then P2. P2, P5 and P7 need P1. Decisions in sections I, B, T, A and S also read the project record.
  - Needs you: P1, P6, P8, P12. P13 is answered (DL-623 item 2). The others each have a Rec (recommendation) you can accept as is.
- **Words used:**
  - *project*: a repo, a folder, an artifact, or what you define (DL-419 item 1).
  - *artifact*: one thing Hylla has read in, on one branch.
  - *space*: today's project record, from terax, the app our desktop is built from.
  - *resource*: another read-in database a project uses, e.g. papers.
  - *.hylla/ folder*: a tracked folder in a repo of shared declarations for that project (DL-465).

<a id="p1"></a>
### P1 · Where a project lives

- **In short:** What is asked: should projects get a real table in settings.db, leaving terax 'spaces' as just one device's tabs, which needs you to amend DL-294?
  - Where does Hylla keep a project's record: its name, colour, parent, linked artifacts?
  - Today the app has 'spaces', an idea from terax, the app our desktop was forked from.
  - A space is {id, name, root folder, environment, colour}. On the Mac all spaces are one untyped blob of JSON in settings.db; on the phone a file, hylla-spaces.json.
  - No Rust code can read it as real data, so no agent, MCP tool or reach check can use it.
  - Your rule DL-294: reuse terax; never make a second store for a fact terax already holds.
  - Why it matters: thirteen other decisions use the project record (P2, P5, P7, P10, P12, I1, I7, B1, B18, T5, A1, S1, S7).
  - Needs you (for b): a new ruling that changes DL-294. In plain words: 'A project's name, root folder and colour live in Hylla's projects table, not in terax's space. A space is only one device's open tabs. The word space leaves the screen.'
    - Why it needs you: DL-294 forbids renaming a terax idea, replacing a working terax structure, or storing a fact twice that terax already holds. Option b does all three.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *SpaceMeta:* the name of terax's loose JSON record for a space today.
  - *DL-294:* your rule to use terax lightly. Never rename a terax idea, never replace a working terax part, and never store twice a fact terax already holds.
  - *terax*: the open-source terminal app our desktop is a hard fork of.
  - *space*: terax's word for a workspace: a folder plus its tabs.
  - *untyped JSON*: data stored as a loose text blob; nothing checks its shape.
  - *Rust table*: a real database table that Hylla's core can read and check.
  - *trusted_paths / artifact_roots*: existing settings tables: folders you trusted, and where ingested artifacts live on disk.
  - *colour slot*: a number picking one colour from the theme's list, as a space's colour does today.
  - *DL-294 'second store'*: your rule against storing the same fact twice when terax already holds it.
- **Q:** Where is the project record, and what is a terax "space" after that?
- **Ruled:** Not a board node (DL-419 item 1). DL-294 refuses "a second store for a fact terax or `trusted_paths` already holds".
- **Code:**
  - `SpaceMeta` ([store.ts](app/src/modules/spaces/lib/store.ts)).
  - On the desktop it is one opaque JSON row, `app.store.spaces`, in `settings.db` ([app_store.rs](app/src-tauri/src/app_store.rs)).
  - The phone keeps `hylla-spaces.json` ([appStore.ts](app/src/lib/appStore.ts)).
  - No Rust project type; no Rust code reads that row as typed data.
- **Options:** **a** add fields to terax's loose space record (SpaceMeta); still no Rust code can read it · **b** a real projects table in settings.db that Hylla's core code can read: id, name, kind, parent, colour slot, archived, its store files, artifacts, resources. It points at the trusted-folder and artifact-folder rows (trusted_paths, artifact_roots), never copies them. A space becomes one device's open tabs.
  - *Means (a):* Grow terax's space record: add parent, kind, artifacts and resources to the space JSON.
  - *Costs (a):* Little now.
  - *Opens or blocks (a):* It stays loose JSON, so no agent, MCP tool or reach check can read it. DL-294 stays as it is.
  - *Means (b):* A projects table in settings.db. It holds id, name, kind, parent, colour slot, archived, its store files, artifacts and resources. It points at the trusted_paths and artifact_roots rows and never copies them. A space becomes one device's tabs.
  - *Costs (b):* A new desktop-authoritative table and one hand-run data step moving your spaces in (DL-445), including an explicit one-time import of the phone's hylla-spaces.json into desktop authority, not a second phone project store.
  - *Opens or blocks (b):* Everything can read projects. Needs the DL-294 change above.
- **Debaters:** All three: b.
- **Rec: b.** A real projects table in settings.db that every part of Hylla can read; a space becomes one device's open tabs, and the word "space" leaves the screen. **Needs you:** a new ruling amending DL-294 for a project's name, root folder and colour.
  - *Why:* b: all three debaters chose it; a stays a blob nothing in Rust can read. Tillsyn kept each project as a database row with a name, colour and icon; its folder paths sat in a separate local file. Note: the Tillsyn comparison itself leaned towards building on terax's space with an id added; the debaters went further.
- **Tillsyn:** a DB row with slug, paths, colour, icon (Tillsyn D2).
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** Which space fields move and which stay, and the explicit one-time import of the phone file. Desktop authority is ruled (card caa15152). DL-635 requires a full local board copy by default, change-only sync while open, and queued offline Send; per-device exclusions and lazy loading are options, while files and photos sync only by opt-in.
- **Card:** `8b5adad3` (earlier draft's P1), `d53ad635`.
- **Unblocks:** Wave 2, the one data step: the projects table that boards, people, agents and applets hang on.
- **Depends on:** [P6](#p6) — P6 b ('you meant something else') may change where a project lives.
- **Depends on:** [F2](#f2) — F2's store registry says which file holds each artifact; b's 'its store files' on the project record must point at it, not copy it (DL-203).
- **Depends on:** DL-624 item 3 — valv maps keys to a project, level, space, agent or applet; this Rec retires 'space' from the screen, so say what a 'space' mapping means.
- **Shapes:** [P2](#p2), [P5](#p5), [P7](#p7), [P10](#p10), [P12](#p12) (a per-project account needs a project record to hang on; `harness_profiles` and `agent_routes` carry no project key today), [I1](#i1), [I7](#i7), [B1](#b1), [B18](#b18), [T5](#t5), [A1](#a1), [S1](#s1), [S7](#s7)

<a id="p2"></a>
### P2 · What a project can be

- **In short:** What is asked: must a project have a folder, or can it be just ingested artifacts?
  - What counts as a project?
  - Ruled: 'a repo, a directory, an artifact, or however the user defines it inside reasonable constraints Hylla sets' (DL-419 item 1).
  - Example: the hylla repo folder is a project. So could be '2024 math papers', ingested but with no folder on this Mac.
  - The question: must a project have a folder?
  - Why it matters: search scope, agents' working folder and sub-projects all lean on the answer.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *artifact*: something ingested into Hylla's graph, e.g. a repo or a set of papers.
  - *kind*: a label for what a project is: code, book, applet.
  - *trust prompt*: the 'do you trust this folder?' question (DL-459).
- **Ruled:** "a repo, a directory, an artifact, or however the user defines it inside reasonable constraints Hylla sets" (DL-419 item 1). A board "links to that project's artifact or artifacts" (DL-466 item 4).
- **Options:** **a** folder only (narrows DL-419; needs you) · **b** a root folder, or at least one ingested thing on a branch (artifact, branch), or both; its kind is a label you declare.
  - **a** → changes [P3](#p3)
  - *Means (a):* Every project is a folder on disk.
  - *Costs (a):* Simpler rules.
  - *Opens or blocks (a):* Narrows DL-419, so only you can pick it. '2024 math papers' with no folder could not be a project. Lets sub-projects (P3) come from folders alone.
  - *Means (b):* A project has a root folder, or at least one ingested artifact on a branch, or both. Its kind is a label you declare.
  - *Costs (b):* Screens must handle a project with no folder.
  - *Opens or blocks (b):* Matches DL-419 as written. Sub-projects then need a stored parent (P3).
- **Debaters:** All three: b.
- **Rec: b.** "Open as project" is its own step after the trust prompt (the trust prompt is DL-459; the separate step is this Rec, not ruled). Archive and delete from day one.
  - *Why:* b matches your ruling as written; all three debaters chose it. The Rec adds two things that are not ruled: 'Open as project' is its own step after the trust prompt, and archive and delete exist from day one. Why delete on day one: in Tillsyn, projects were easy to make and impossible to delete, leaving five orphans.
- **Tillsyn:** easy to make, impossible to delete: five orphans (Tillsyn D2).
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** DL-419 leaves 'reasonable constraints' open; nobody has listed them.
- **Card:** `8b5adad3`.
- **Unblocks:** Wave 2, the one data step: the projects table, and "Open as project" after the trust prompt.
- **Depends on:** [Q3](#q3) — Q3 wants one trust prompt (three exist); the 'Open as project' step must fit inside it.
- **Shapes:** [P3](#p3), [P4](#p4), [P10](#p10), [I7](#i7), [S6](#s6), [U2](#u2), [A1](#a1)

<a id="p3"></a>
### P3 · Sub-projects

- **In short:** What is asked: how does Hylla know one project sits inside another: from folders, a hand-set parent, or a stored parent filled in from folders?
  - How does Hylla know one project sits inside another?
  - Example: project 'hylla' contains sub-project 'hylla/app' (the desktop app).
  - Boards 'per project and nested sub-project' are in your MVP bar (DL-403 item 11).
  - Why it matters: levels and who reaches what (L1, L4) and the board view (B11) use this.
  - If left alone: no nesting, which the MVP bar requires.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *sub-project*: a project inside another project.
  - *parent field*: a stored 'this project's parent is X'.
  - *cycle*: A inside B inside A; impossible, so refused.
- **Ruled:** boards "per project and nested sub-project" are in the MVP bar (DL-403 item 11).
- **Options:** **a** worked out from folders; nothing stored · **b** you set each project's parent by hand · **c** a stored parent, filled in from the folders; loops (A inside B inside A) refused.
  - *Means (a):* hylla/app is a sub-project because its folder is inside hylla's folder. Nothing stored.
  - *Costs (a):* Nothing to store.
  - *Opens or blocks (a):* Fails for a project with no folder (allowed if P2 b). Moving a folder silently changes nesting.
  - *Means (b):* You set each project's parent.
  - *Costs (b):* Manual work for every project.
  - *Opens or blocks (b):* Works for folder-less projects.
  - *Means (c):* The parent is stored, filled in automatically from folder nesting; you can set it for folder-less projects; loops are refused.
  - *Costs (c):* A stored field plus an auto-fill step.
  - *Opens or blocks (c):* Works for both kinds of project.
- **Debaters:** All three: c.
- **Rec: c.** Store each project's parent: filled in from the folders, set by hand for a project with no folder; loops are refused.
  - *Why:* c: free from folders, and still works for projects with no folder. All three debaters chose it. Tillsyn had no sub-projects; the Tillsyn comparison leaned to folders only (a).
- **Tillsyn:** no sub-projects ([PL] §6.A).
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** Not designed: what happens when the stored parent and the folders later disagree (a folder is moved).
- **Card:** `8b5adad3`.
- **Unblocks:** Wave 2, the one data step: each project's stored parent, so sub-projects exist.
- **Depends on:** DL-403 item 11 — boards per project and nested sub-project; say whether each sub-project gets its own board file ([B1](#b1)) and audit log ([U2](#u2)).
- **Shapes:** [L1](#l1), [L4](#l4), [B11](#b11), [I7](#i7), [T5](#t5), [A1](#a1)

<a id="p4"></a>
### P4 · A project's artifact branches

- **In short:** What is asked: does each artifact in a project name its own branch (default main), or follow whatever branch you are on?
  - A project links to artifacts. Which git branch of each one does it use?
  - Example: project 'hylla' links the hylla code (branch main) and the bage docs pinned to a release branch.
  - You switch to work on branch wt-dl456. Does the bage docs link move too?
  - Ruled: ingest reads ONE declared branch, default main (DL-348 item 5).
  - If left alone: unclear which branch's graph an agent reads.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *artifact entry*: one line in the project record: 'this artifact, this branch'.
  - *branch level*: working inside one git branch of a project.
  - *loud refusal*: Hylla stops and says why, instead of guessing.
- **Q:** Which branch of each linked artifact does a project use?
- **Ruled:** ingest reads "ONE DECLARED branch, default `main`" (DL-348 item 5).
- **Options:** **a** each linked artifact names its own branch, default main · **b** every linked artifact follows the branch you are working on.
  - *Means (a):* Each artifact entry says its branch, default main. A branch-level agent reads that branch's artifact if it was ingested; if not, Hylla refuses and names it.
  - *Costs (a):* One field per entry.
  - *Opens or blocks (a):* Nothing moves without you saying so.
  - *Means (b):* Every artifact follows the branch you are on.
  - *Costs (b):* Nothing to store.
  - *Opens or blocks (b):* A docs artifact pinned to a release would silently move to your work branch.
- **Debaters:** Foundation and Path: a. Person: b; Foundation objects that a docs artifact pinned to a release would move silently.
- **Rec: a.** Each linked artifact names its own branch, default main. An agent working on a branch reads that branch's copy if it was ingested; if not, Hylla refuses and names it.
  - *Why:* a never moves an artifact silently and fits 'one declared branch'. Foundation and Path chose a. Person chose b; Foundation objected that pinned docs would move silently.
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** None.
- **Card:** none (new).
- **Unblocks:** Wave 2, the one data step: each artifact in a project names its own branch.
- **Shapes:** [F10](#f10), [A2](#a2)

<a id="p5"></a>
### P5 · Resources

- **In short:** What is asked: is a project's list of resources (papers, other databases) kept on the project record or as a board node?
  - A board can link to 'resources': other ingested databases, papers to review, research (DL-466 item 4, DL-467 item 2).
  - Example: project 'hylla' lists the sales DB and the 2024 papers as resources. A card relies on the 2024 papers.
  - The question: where is a project's resource list kept?
  - If left alone: cards cannot point at a resource in a way the board graph can show.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *resource*: something a project uses that is not its own code: another ingested database, papers, research.
  - *project record*: the P1 projects table.
  - *board root node*: one node on the board standing for the project itself.
- **Ruled:** a board "can also link to other ingested databases in Hylla as resources" (DL-466 item 4). DEPENDS ON may link "a resource: an ingested database, a set of papers to review, research" (DL-467 item 2).
- **Options:** **a** a list on the project record · **b** one node on the board standing for the project, linked to each resource (DL-419 item 1 says a project is not a board node).
  - *Means (a):* The project row lists its resources. A card links to one with the relies-on link (name open) through an anchor (F1).
  - *Costs (a):* One field on the P1 table.
  - *Opens or blocks (a):* The link shows in the board graph. Not-yet-ingested papers follow F2 c (chosen 2026-10-30): linked by address or path, shown as not ingested.
  - *Means (b):* A root node on the board, with links to each resource.
  - *Costs (b):* A new node type.
  - *Opens or blocks (b):* Clashes with your DL-419 item 1: a project is not a board node.
- **Debaters:** Foundation and Person: a. Path: silent.
- **Rec: a**, plus a card links to a resource by DEPENDS ON (name: [B5](#b5)) through an anchor ([F1](#f1)), so the link shows in the board graph. A resource not yet ingested: [F2](#f2) c (chosen 2026-10-30, DL-752): linked by address or path, shown as not ingested, ingested later by core on request.
  - *Why:* a fits DL-419. Foundation and Person chose it; Path was silent.
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** None here; F2 is answered (c, DL-752); the link's name is decided in B5.
- **Card:** `251f7ce2`.
- **Unblocks:** Wave 2, the one data step: a project's list of resources, and cards that link to one.
- **Depends on:** [B4](#b4) — a resource link is a DEPENDS ON through an anchor; B4 sets its storage and the 'target must exist' rule.
- **Shapes:** [A2](#a2), [U2](#u2)

<a id="p6"></a>
### P6 · "Branches or spaces"

- **In short:** What is asked: when you said 'branches or spaces', did you mean git-style branches for any work, with 'space' not a separate idea?
  - You once said: 'how the projects work, branches, whether or not those are branches or spaces'.
  - Nobody is sure what you meant. This is a check, not a design choice.
  - One reading (from the planning agent that speaks for you): you meant git-style branches for any work, not a second idea.
  - Your DL-419 item 2 already rules branches 'in git's sense' for anything: same work, diverged, to be merged (a children's book, a thesis).
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *branch*: a copy of the work that goes its own way and is later merged back, as in git.
  - *space*: terax's word for a workspace (a folder plus tabs); P1 removes it from the screen.
- **Q:** Your words: "how the projects work, branches, whether or not those are branches or spaces". What did you mean?
- **Debaters:** Person reads it as git-style branches for non-code work (DL-419 item 2), not a second concept. Foundation: ask. Path: silent.
- **Options:**
  - **a** Yes: you meant git-style branches for any work.
    - *Means:* Branches work like git for any project, code or not (a thesis, a children's book). 'Space' is not a separate idea.
    - *Costs:* Nothing new.
    - *Opens or blocks:* P1 and the levels section stand as written.
  - **b** No: you meant something else.
    - *Means:* You say what you meant, in the comment field.
    - *Costs:* Unknown until you say.
    - *Opens or blocks:* May change P1 (where a project lives) and L1 (what a level is).
- **Rec: a.** You meant git-style branches for any work, as your DL-419 item 2 already rules; 'space' is not a second idea. **Needs you:** only you know what you meant.
  - *Why:* This reading matches DL-419 item 2. It came from Person, the planning agent that speaks for you. Foundation said 'ask'; Path was silent.
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** Only your words settle it.
- **Card:** none.
- **Unblocks:** No build step: it fixes what "branches or spaces" means, so every later word about projects reads one way.
- **Shapes:** [K9](#k9), [P1](#p1), [L1](#l1)

<a id="p7"></a>
### P7 · The `.hylla/` import

- **In short:** What is asked: how is a repo's .hylla/ folder stored in settings.db, and which wins when project and global settings differ?
  - A repo may carry a tracked .hylla/ folder of shared declarations: workflows, agent definitions, prompt groups, taxonomies, lagom policies (DL-465).
  - They affect that project only. Opening the project shows what would change and asks first. Only in a trusted folder.
  - Example: open bage; its .hylla/ brings 2 workflows and 1 agent-limit policy.
  - Today nothing reads project settings from .hylla/.
  - The question: how are they stored in settings.db, and which wins when project and global settings differ?
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *.hylla/ folder*: a folder inside a repo holding shared Hylla declarations, in JSON.
  - *declaration*: a definition you write (a workflow, a prompt) that Hylla checks and runs.
  - *lagom policy*: a rule in lagom, Hylla's tool that limits what an agent may do.
  - *narrows only*: a project's policy can make an agent more limited, never less.
  - *overlay*: project rows laid on top of global ones; the project's wins inside that project.
  - *precedence*: which setting wins when two disagree.
- **Ruled:** `settings.db` stays "the one runtime truth"; THAT PROJECT ONLY; JSON; show the change and ask; trusted folder only (DL-465 items 1-5).
- **Code:** no reader of project settings (workflows, agents, prompts, taxonomies, lagom) in `.hylla/`. Today `.hylla/` is only:
  - read by the legacy-corpus migration (`LEGACY_DIR`, [data.rs](crates/hylla-cli/src/cmd/data.rs));
  - skipped by ingest (`SkipRule::Dir(".hylla")`, [skiplist.rs](crates/hylla-ingest/src/skiplist.rs));
  - written into RunDirs (`workspace/.hylla/agent-protocol.md`, [lib.rs](crates/hylla-agent-skill/src/lib.rs)).
  - There is no `.hylla/skills/` loader: [skill.rs](crates/hylla-mcp/src/tools/skill.rs) ships a fixed `BUILTIN_SKILLS` table, and its module doc calls the loader "a later build unit".
- **Options:** **a** the repo's settings are stored as rows in settings.db, tagged with the project's id and laid over your global settings; when two disagree, the order is: a value given in the call, then the project, then the artifact type, then global; an agent-limit policy (lagom) from .hylla/ can only make agents more limited · **b** a settings file per project (against DL-465 item 1).
  - *Means (a):* Imported as rows tagged with the project's id. Order: a value given in the call > project > artifact type > global. A lagom policy from .hylla/ can only narrow. One import screen: 'Brings: 2 workflows · 1 lagom policy (narrows only) · Apply · Not now'.
  - *Costs (a):* A project id on settings rows, an import screen, a merge rule.
  - *Opens or blocks (a):* settings.db stays the one truth (DL-465 item 1). A shared repo can never widen what an agent may do.
  - *Means (b):* Each project keeps its own settings file.
  - *Costs (b):* A second settings store.
  - *Opens or blocks (b):* Breaks DL-465 item 1 (settings.db is the one runtime truth).
- **Debaters:** All three: a, with one import screen: "Brings: 2 workflows · 1 lagom policy (narrows only) · Apply · Not now".
- **Rec: a.** Store the repo's settings as rows in settings.db, tagged with the project, used only in that project; your local settings win over them (DL-491 item 4); ask before applying; an agent-limit policy (lagom) from a repo can only narrow, never widen.
  - *Why:* b breaks your ruling; all three debaters chose a. Narrow-only is there so a repo you clone cannot give agents more power on your machine.
- **Your answer so far:** Ruled by DL-491 item 4 (2026-10-04, board card d769b84b): a project's tracked .hylla/ is imported into settings.db for that project, with your approval; **your local settings win**. Storage is a; the Rec's order (project above global) is replaced: local wins.
- **Missing to decide:** 'Narrows only' for an imported lagom policy is the plan's proposal, not ruled. Export back to the folder (DL-465 item 5) is not designed.
- **Card:** `ffe71824`.
- **Unblocks:** Wave 5: the `.hylla/` import into settings.db.
- **Note:** an imported .hylla/ may not set or change a valv key mapping unless you see it and explicitly approve it (DL-624 item 3).
- **Shapes:** [P8](#p8), [P10](#p10), [B7](#b7), [S9](#s9), [P11](#p11)

<a id="p8"></a>
### P8 · What the first import carries

- **In short:** What is asked: should the first .hylla/ import carry your ruled list as is, drop taxonomies, or also carry applet manifests?
  - Your ruled list: workflows, agent definitions, prompt groups, taxonomies, lagom policies (DL-465 item 2).
  - There are two separate asks: (1) cut taxonomies for now? (option b; Rec: no, keep all five = a). (2) add applet manifests? (option c; Rec: yes).
  - Example: a repo holding an applet also carries the applet's description file, so a teammate gets it on import.
  - If you say no to c: applets travel some other way, decided in A5. A teammate opening a repo does not get its applet on import. Costs nothing now.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *taxonomy*: a declared list of categories, e.g. failure kinds.
  - *applet*: a small app you build that runs inside Hylla; each one is its own project (DL-343 item 3).
  - *applet manifest*: the file describing an applet; its contents are not designed yet.
- **Ruled:** "workflows, agent definitions, prompt groups, taxonomies, lagom policies" (DL-465 item 2).
- **Options:** **a** all five kinds you ruled · **b** all but taxonomies (narrows your ruling; needs you) · **c** also carry each applet's description file (applet manifest; extends your ruling; needs you).
  - **c** → changes [A5](#a5)
  - *Means (a):* Import exactly your ruled list: all five kinds.
  - *Costs (a):* Nothing beyond P7.
  - *Opens or blocks (a):* Nothing to rule.
  - *Means (b):* The first import skips taxonomies.
  - *Costs (b):* Slightly less to build.
  - *Opens or blocks (b):* Narrows your ruling, so only you can pick it. No debater asked for this.
  - *Means (c, Rec, on top of a):* 'Applet manifest' goes on the import list. What is inside one is not designed yet. Applet design is a later session (DL-419 item 4).
  - *Costs (c):* One extra import kind.
  - *Opens or blocks (c):* Extends your ruling, so only you can pick it. Changes applet settings and sharing (A5).
- **Debaters:** All three: a; c is yours.
- **Rec: a, and yes to c**: the first import carries the kinds you ruled (DL-465 item 2, widened by DL-491 item 4 with skills and project defaults), plus each applet's description file (applet manifest), because an applet is a project ([A1](#a1)). **Needs you** for c.
  - *Why:* all three debaters chose the ruled list. The Rec says yes to manifests because an applet is its own project (DL-343 item 3), so its description can travel with it.
- **Your answer so far:** a, and wider, by DL-491 item 4 (2026-10-04, board card d769b84b): .hylla/ carries workflows, skills, agent definitions, prompt groups, taxonomies, lagom policies, and project defaults (when enrichment runs; the lint, format and test commands). Taxonomies stay, so b is out. c (applet manifests) is not named: **still needs you**.
- **Missing to decide:** c (applet manifests). What an applet manifest contains is not defined.
- **Card:** `ffe71824`.
- **Unblocks:** Wave 5: what the first `.hylla/` import carries (applet description files too, if you say yes).
- **Shapes:** [A5](#a5)

<a id="p9"></a>
### P9 · Machine files out of `.hylla/`

- **In short:** What is asked: should this Mac's own files (MACHINE.md, card evidence) move out of .hylla/ to a home-folder file and app data, after checking Claude Code's docs?
  - Rec: a. Check Claude Code's memory docs first, then move the files.
  - Your rule: machine-only files do not live in .hylla/ (DL-465 item 6).
  - Today the repo breaks it: CLAUDE.md pulls in .hylla/MACHINE.md (this Mac's disk paths), and card evidence sits in .hylla/evidence/.
  - The question: where do they go?
  - If left alone: the repo breaks its own ruling, and a shared .hylla/ would mix declarations with one Mac's files.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *machine file*: a file that only makes sense on this one Mac, e.g. disk paths.
  - *@ import*: a line in CLAUDE.md that pulls another file into every agent session.
  - *Context7*: the docs lookup tool every agent must use for evidence (DL-345 item 7).
  - *app data*: Hylla's own data folder on this Mac.
- **Ruled:** "Machine-local files do not live in" `.hylla/` (DL-465 item 6).
  - `.hylla/` now means three different things:
    1. a TRACKED folder of project declarations (DL-465);
    2. card attachments, by default (DL-520 item 1);
    3. machine files and evidence, which must leave (DL-465 item 6). Evidence lives only while a card, lane or the prototype links it, then goes (DL-540 item 1).
  - In this repo, the `/.hylla/*` rule in `.gitignore` ignores all of `/.hylla/*` except `config.example.toml`. A tracked declaration folder here needs that rule changed.
- **Code:** [CLAUDE.md](CLAUDE.md) imports `@.hylla/MACHINE.md`; card evidence lives under `.hylla/evidence/`.
- **Options:**
  - **a** check docs, then move.
    - *Means (a, Rec):* First check Claude Code's memory docs with Context7. Then move MACHINE.md to a file in your home folder, loaded by an @ import. Change the CLAUDE.md line that loads it in the same change. Copy card evidence into Hylla's app data folder before removing it from .hylla/.
    - *Costs:* Small.
    - *Opens or blocks:* Meets DL-465 item 6. Checking first avoids breaking the @ import that loads MACHINE.md into every session.
  - **b** leave as is.
    - *Means:* Keep them in .hylla/ (git does not track it).
    - *Costs:* None now.
    - *Opens or blocks:* Breaks DL-465 item 6.
- **Debaters:** All three: check Claude Code memory docs with Context7, then move; lean a home-directory file pulled in by an `@` import.
- **Rec: a.** Check Claude Code's memory docs with Context7, then move the files. The `CLAUDE.md` line that loads MACHINE.md changes in the same step; card evidence is copied into app data before it leaves `.hylla/`.
  - *Why:* it is your ruling. The docs check guards the @ import. All three debaters agree.
- **Your answer so far:** No answer recorded yet.
- **Missing to decide:** The exact new paths for MACHINE.md and the evidence are not named.
- **Card:** `ffe71824`.
- **Unblocks:** Wave 5: moving machine-only files out of a project's `.hylla/` folder.
- **Shapes:** [P10](#p10)

<a id="p10"></a>
### P10 · Card attachments in a project

- **Updated 2026-10-09 (your comment on card ae8a9cc9), read this first:**
  - **Every attachment lands in the project's `.hylla/attachments/`** (for now, the folder Hylla works in; for us, `main`), whoever adds it. That includes agents through MCP, and a marked-up copy.
    - Where an attach path does not copy yet is tracked on the board (DL-520; card "Attachments: every path copies into .hylla/attachments…").
  - **Settings, per project:** you can change the default folder. It changes the default for that project.
  - **At the moment you attach** (a new card, a comment, an answer), you can pick a different place.
  - **Before sending:** you can remove an attachment you just added, without losing what you typed.
  - **After sending:** you can move a misplaced attachment to the right place, and its link moves with it (the Move… below).
  - **Trust:** files inside a trusted folder never prompt (DL-459, the VS Code model). The prompt you saw came from a file outside every trusted folder. That's correct behaviour for that file, and wrong placement on my part.
- **In short:** What is asked: once projects exist, how does a card's file move out of `.hylla/attachments/` (or get deleted) without breaking the card?
  - Ruled for now: a card's files go to the open project's `.hylla/attachments/` folder (DL-520; your answer 1a, 2026-10-05). This changes when projects are done.
  - The need: a simple tool that **moves** a file from `.hylla/attachments/` to another place in the repo and **moves the card's link with it**, or **deletes** it and leaves "attachment deleted" on the card.
  - A separate, plain error when a file **simply can't be found** (moved or deleted outside Hylla), different from "deleted through Hylla".
  - It must never slow the app down: no scanning on open, no blocking the board.
  - Built only once the projects decisions here are settled, at the logical point in that work. Not before.
- **Words used:**
  - *attachment link*: the card's record of where its file is, with its metadata.
  - *attachment deleted*: what a card shows when the file was removed through Hylla on purpose.
  - *can't be found*: what a card shows when the file is gone and Hylla didn't remove it.
- **Ruled:** files go to `.hylla/attachments/` for now (DL-520; developer answer 1a, 2026-10-05).
  - Outside a repo, you pick a folder through Hylla's browser; phone attachments follow DL-473; both devices attach through one component (DL-520 items 2-4).
  - The attachment record carries `added_at` (RFC 3339 UTC; older records show "time not recorded") and `folder`, stored exactly once (DL-539). Built.
  - One shared '+' on phone and desktop; each attachment is tied to the comment or creation it came with, plus its metadata (DL-532 item 3).
  - Attachments you add yourself are trusted (DL-534 item 1).
  - Planned: a file dropped onto a card reuses the same '+' path (card 32d38bf8).
- **Options:** to be discussed with you in the prototype walkthrough. First thoughts, not yet debated:
  - **a** a "Move…" and "Delete…" action on the attachment in the card, which updates the link in the same write.
  - **b** the same, plus a CLI/MCP command for agents and scripts.
  - "Can't be found" is checked only when the card is opened or the file is used, never by a background scan.
- **Your answer so far:** Discuss in the walkthrough; build after projects (2026-10-05).
- **Missing to decide:** where moved files may go (any path in the repo, or declared folders); what "attachment deleted" keeps (name, size, who, when).
- **Unblocks:** card attachments that survive a project being reorganised.
- **Depends on:** [P9](#p9) — once .hylla/ holds tracked declarations, .hylla/attachments/ is committed and shared unless the ignore rule splits it: a privacy risk.
- **Depends on:** [B16](#b16) — a card B16 moves leaves its attachments in the old project's .hylla/attachments/; say how they move or relink.
- **Depends on:** [F3](#f3) — F3 already defines link states (gone, changed, moved, pruned, outside reach); attachment states should reuse them (DL-546 item 3: one solution per job).
- **Shapes:** [B19](#b19)

<a id="p11"></a>
### P11 · Secrets: where keys live and who can read them

- **In short:** What is asked: questions 1 and 2 are answered (DL-624). The rest stays for the talk: should API keys reach only the projects and agents that need them, and how?
  - Today your keys sit in `~/.zshrc` and in the macOS Keychain app.
  - Anything in `~/.zshrc` is in every shell, so every terminal and every agent started from one can read every key.
  - What you want: a key reaches only the projects and processes that need it. Never global in the shell. Never in argv. Never in settings.db.
  - Already ruled and built: settings.db keeps key NAMES only; the value comes from the environment when an agent starts (DL-164, DL-206, SPEC INV-205).
  - Already ruled: a key never goes in argv, only in the spawned agent's environment (DL-206 item 4).
  - The gap: nothing scopes a key. One `OPENROUTER_API_KEY` is seen by every route, project and agent. Your roadmap names this as owed (RM34).
  - Example: project 'bage' uses an OpenRouter key; project 'hylla' uses another. Today both agents read whichever key the shell exported.
  - **Since DL-553:** valv, a separate package Hylla depends on, is the planned vault and key broker, with its own store apart from settings.db (DL-553 items 2-3). Question 3's "Keychain first" Rec below was written before it. See [K1](#k1) and [K4](#k4).
  - **Since your answers (2026-10-12):** all of valv is MVP, and Hylla's MVP waits on it (DL-621 item 1). Valv holds keys and releases them into the outgoing call (DL-622 item 1). Question 3's "Keychain first" is outdated: valv's own vault holds values (DL-553 item 3).
  - **Since DL-624 (card 003ef3d1):** valv is the only holder of keys (item 2). Each key is stored once; a project, level, space, agent or applet maps to it; a mapping changes only with your approval; agents see only names and descriptions (item 3).
  - Question 1 (RM34) is answered, split in two (orch's split of the old valv card's item 6; [K1](#k1)): **6a**, the binding per project, level, space, agent or applet, is MVP, ruled (DL-624 item 3; your answer 5 on card 003ef3d1: "each project, level, space, or agent, or applet, gets its own set of keys … pointers to the global valv"); **6b**, short-lived minted per-task keys, is after MVP (DL-624 item 7). Only 6b stays later.
  - Our own development keeps today's setup until valv ships; DL-206 item 4 stands until then (DL-624 item 8).
  - Questions 1 and 2 are answered (DL-624 items 2, 3 and 7). The rest are for the talk.
- **Words used:**
  - *secret / key*: an API key or token. Its VALUE is the secret; its NAME (e.g. `OPENROUTER_API_KEY`) is not.
  - *env (environment)*: the named values a program gets when it starts. A child process inherits its parent's.
  - *argv*: the command line itself. Other programs on the Mac can read it, so a key there leaks.
  - *at spawn*: the moment Hylla starts an agent.
  - *RunDir*: the short-lived folder each agent Hylla starts runs in, with its own settings.
  - *lagom*: Hylla's tool that fixes what an agent may do.
  - *Keychain*: macOS's built-in store for passwords and keys.
  - *secret manager*: a tool like 1Password CLI (`op`) or Bitwarden CLI (`bw`) that hands out a key on request.
  - *reference*: a pointer to a key, never the key itself, e.g. "Keychain item 'hylla/openrouter'" or "op://Dev/OpenRouter/key".
  - *key_command*: a declared command Hylla runs to fetch a key (like Claude Code's `apiKeyHelper`).
- **Q:** Where do key values live, and how does each agent get only the keys it needs?
- **Ruled:**
  - Key NAMES persist in settings.db; values come from the environment at spawn; every write path refuses a value before saving, naming only the variable (DL-164; SPEC INV-205; HYLLA §1 SECRETS).
  - Resolve the NAME against the live process environment at spawn, never from settings.db; a key reaches the agent only through its env, never argv (DL-206 items 1, 2, 4).
  - `direnv` / `.env` is the documented way to fill that environment without `~/.zshrc` (DL-206 item 3).
  - `key_command` is DEFERRED: a shareable definition that runs a command to fetch a key is code execution on every importer. It ships only once the import boundary is structural: settable only from your local layer, never from an imported definition, approved per command (DL-206).
  - `argv` is stored as you declared it; Hylla does not scan it for secrets (DL-289).
  - A declared command secret source is stored as declared, with a plain warning where it is typed; never scanned, never refused by kind (DL-290).
  - Roadmap: per-project, per-route and per-workflow key binding, so an agent gets exactly the one key its declaration named and cannot list the others; "hide keys even from the user's own LLMs" (RM34 in [DEFERRED.md](docs/DEFERRED.md), dev-ruled 2026-09-07; listed as "scoped credentials" in [PLATFORM_VISION.md](docs/PLATFORM_VISION.md)).
- **Code:**
  - The names-only refusal: `reject_env_values` in [harness.rs](crates/hylla-settings/src/harness.rs); the on-disk lock `crates/hylla-settings/tests/secret_on_disk.rs` (SPEC INV-205).
  - The desktop app has a Keychain store: `keyring` `=3.6.3` in [Cargo.toml](app/src-tauri/Cargo.toml), commands in [secrets.rs](app/src-tauri/src/modules/secrets.rs) (`secrets_get`, `secrets_set`, `secrets_delete`, `secrets_get_all`). Its own comment says they are registered only while the in-app AI chat is on, its only reader. Linux falls back to a plain mode-0600 JSON file.
  - A keyword search found no secret-source or `key_command` code in `crates/` (not proven).
  - Names-only is enforced for every name, so a non-secret folder path (an account folder, `CLAUDE_CONFIG_DIR`) is refused like a key (`reject_env_values`). The only stored values are the five DL-387 switches, set to "1" ([deny.rs](crates/hylla-harness/src/deny.rs)). See [P12](#p12).
  - Option c's clean env is already built for **workflow agents**: the spawn clears the environment and passes only the profile's `env_names` (`env_clear()` in [spawn.rs](crates/hylla-harness/src/spawn.rs); `resolve_step_credentials` in [step.rs](crates/hylla-runtime/src/step.rs)). Still open for terminals.
- **New real examples (DL-549 item 2: keys read by NAME, never stored in settings.db or git; the names come from the TestFlight cards e51e4c7a and d85db667, not the DL; read by name, the `APPLE_API_*` names by the iOS scripts; Apple push is on, DL-588):** `HYLLA_APNS_KEY_PATH`, `HYLLA_APNS_KEY_ID`, `APPLE_API_KEY`, `APPLE_API_ISSUER`, `APPLE_API_KEY_PATH`.
- **Your own-time task:** card 23102683 holds a ready prompt for a separate Claude Code session in your home folder. It moves secrets out of `~/.zshrc`, then tidies the file:
  - startup time (zprof);
  - dead entries, such as ccswitch;
  - needless aliases, such as pip→pip3;
  - helpers such as zrc-h;
  - the doubled `export export` line.
- Related backlog card: cd7f40ed (move keys off the Keychain).
- **Options:** first thoughts, not yet debated. They can combine.
  - **a** keep today's model: names in settings.db, values from your shell, filled per folder by `direnv` instead of `~/.zshrc`.
    - *Means:* move keys out of `~/.zshrc` into per-repo `.envrc` files that pull from Keychain; no Hylla code.
    - *Costs:* none in Hylla. Every agent started in that folder still sees every key the folder exports.
    - *Opens or blocks:* fixes "global in every shell"; does not scope per agent or log who read what.
  - **b** per-project secret scopes, resolved at spawn from declared references.
    - *Means:* a project (or route, or workflow) declares "this agent gets `OPENROUTER_API_KEY` from Keychain item X" or "from `op://…`". At spawn Hylla resolves only those and puts them in that agent's env. No value is ever in a file.
    - *Costs:* outdated by DL-624 item 3: mappings live in valv, through [K9](#k9)'s chain, not a scope table on the project record; a resolver per source (Keychain, 1Password CLI, Bitwarden CLI) declared as data, never compiled in.
    - *Opens or blocks:* the RM34 answer. A command-based source re-opens the DL-206 `key_command` risk unless set only from your local layer.
  - **c** per-agent RunDir env under lagom.
    - *Means:* every agent Hylla starts gets a clean env: only the keys its declaration names, nothing inherited from your shell. lagom seals it so the agent cannot widen it.
    - *Costs:* finding every key an agent needs up front; a missing one fails loud by name.
    - *Opens or blocks:* stops an agent reading keys it was never given. Works with a or b as the value source.
  - **d** audit which process read which key.
    - *Means:* each spawn writes a row to the audit log: run, agent, key NAME, source, time. Never the value.
    - *Costs:* small, on top of the existing audit trail.
    - *Opens or blocks:* answers "which of my keys did that agent get?" (RM34).
  - **e** rotation.
    - *Means:* since only references are stored, rotating a key is changing it in Keychain or 1Password; the next spawn picks it up. Optional: a reminder from a declared age.
    - *Costs:* nothing for the basic case; the reminder is extra.
    - *Opens or blocks:* no file or row to clean up after a leak.
- **Debaters:** not debated yet.
- **Open questions for you** (each Rec is a first thought, not a ruling):
  1. Is scoped secrets MVP, or stays roadmap (RM34 says roadmap)? Only you can move a ruled requirement's scope (DL-348 item 11).
     - **Answered:** 6a, the binding, is MVP, ruled (DL-624 item 3, your answer 5); 6b, short-lived minted keys, is after MVP (DL-624 item 7). See [K1](#k1).
     - The earlier Rec here (keep RM34 roadmap) came before DL-621. It is withdrawn.
     - Still worth doing now on your own Mac, with no Hylla code: **a** (keys out of `~/.zshrc`). Our own dev keeps today's setup until valv ships (DL-624 item 8).
  2. What is the unit of scope: project, route, workflow, or agent? **Answered (DL-624 item 3):** project, level, space, agent or applet, each holding mappings to one stored key.
  3. Which sources first: macOS Keychain only, or also 1Password CLI and Bitwarden CLI? *Rec* (written before DL-553): Keychain first. **Since DL-624 item 2:** valv is the only key holder, so other sources would feed valv, not agents.
  4. May a declared source run a command (1Password, Bitwarden)? *Rec:* only from your local settings layer, never from an imported `.hylla/` or shared workflow, with a per-command approval, as DL-206 requires.
  5. Should agents start with a clean env (**c**), not your shell's? *Rec:* yes for agents Hylla starts; terminals you open yourself keep your shell.
     - Your answer since: your own terminals are sandboxed by default (DL-621 item 4), strict by default and configurable (DL-624 item 6). A reveal takes Touch ID or Face ID, never a typed key (DL-626 item 2).
  6. Log key reads in audit (**d**)? *Rec:* yes, names and source only, never values.
  7. Rotation reminders? *Rec:* not now; references make rotation a Keychain edit.
  8. Linux plain-file fallback? *Rec:* name it on the Linux roadmap; no MVP claim (RM34 says Linux is part of this work).
- **Rec:** none yet. Discuss first; the per-question Recs above are only to start the talk.
- **Your answer so far:** raised by you 2026-10-06: keys only where needed, never global, never argv, never settings.db. Questions 1 and 2 answered on card 003ef3d1 (DL-624 items 2, 3 and 7).
- **Missing to decide:** the sources that feed valv; rotation reminders; the Linux fallback.
- **Unblocks:** a written secrets design: key scopes per project and agent, and the audit of who read which key (RM34).
- **Depends on:** [P7](#p7) — the .hylla/ import is the 'structural import boundary' DL-206 needs before key_command; an imported file may set a valv key mapping only with your explicit approval (DL-624 item 3).
- **Depends on:** [K1](#k1) — K1 holds the one Rec for 'MVP or roadmap'; question 1 here is answered there (DL-621 item 1, DL-624).
- **Shapes:** [B18](#b18), [P12](#p12), [K4](#k4), [U1](#u1)

<a id="p12"></a>
### P12 · Which Claude account a project's agents use (work and personal)

- **In short:** What is asked: should each project's agents sign in with their own Claude Code account, set per project or globally, and how is that declared without storing secrets?
  - Claude Code has no profiles. Each config folder is its own login: `CLAUDE_CONFIG_DIR=~/.claude-work claude` (your note `claude-code-multiple-accounts.md`).
  - On macOS the Keychain login is keyed by that folder's path, so two logins never overwrite each other.
  - `gh` works the same way with `GH_CONFIG_DIR`.
  - Your intent: each agent call takes its account from config, per project or global (DL-483 scopes), as a simple env var on the agent's start. Example: work projects on the work account, personal ones on yours.
  - **Today this is NOT built.** You expected it was ("we will need to confirm that"). The code says no (read 2026-10-06).
  - MVP is Claude Code only (DL-417), so this is about Claude Code first.
- **Words used:**
  - *account folder*: the folder `CLAUDE_CONFIG_DIR` names. It holds one login. It is a path, not a secret.
  - *harness profile*: the saved row that says how to start a harness: its command line (`argv`), the env variable NAMES to pass (`env_names`), its auth mode.
  - *route*: the saved row that says which profile an agent kind uses.
  - *env_names*: variables copied BY NAME from Hylla's own environment when an agent starts. The value is never saved.
- **Q:** Where does the account folder for a project's agents come from?
- **Ruled:**
  - An env VALUE is never stored; only NAMES; the value comes from the environment at spawn (DL-164, DL-206 item 1).
  - The one exception: five feature-off switches set to "1" (DL-387 item 4). `CLAUDE_CONFIG_DIR` is not one of them.
  - `argv` is stored as declared (DL-289).
  - Every setting has global, per-project and temporary scopes (DL-483). Not built.
  - A project's `.hylla/` holds declarations, never machine paths (DL-465 items 2 and 6). A home-folder path is machine-local, so it never goes in `.hylla/`.
  - Each agent Hylla starts gets its own RunDir and settings, the required default (SPEC INV-200).
- **Code today (read 2026-10-06):**
  1. A workflow step names an agent kind → its route (`agent_routes`, keyed by agent kind only) → a harness profile (keyed by name). No project key on either ([migrate.rs](crates/hylla-settings/src/migrate.rs)).
  2. At spawn, each `env_names` variable is read from Hylla's OWN environment (`resolve_step_credentials`, [step.rs](crates/hylla-runtime/src/step.rs)). The child starts from `env_clear()` plus those only ([spawn.rs](crates/hylla-harness/src/spawn.rs)). The shipped claude profile passes `PATH`, `HOME`, `USER` ([harness_profiles.json](crates/hylla-settings/seed/harness_profiles.json)).
  3. A stored value is refused for every name, a folder path included (`reject_env_values`, [harness.rs](crates/hylla-settings/src/harness.rs)).
  4. **No "env prefix" exists** for agents declared in settings. The profile's `prefix` is always empty from settings (`to_harness_profile`, [routes.rs](crates/hylla-runtime/src/routes.rs)).
     - A stored `env CLAUDE_CONFIG_DIR=… claude` command line saves, but makes `env` the program. The claude adapter refuses a program word the floor does not vouch for (test `an_unvouched_prefix_or_program_refuses`, [claude.rs](crates/hylla-harness/src/adapters/claude.rs)).
  5. Nothing in `crates/` sets `CLAUDE_CONFIG_DIR` (rg). The claude RunDir folder holds only the generated `--settings` and `--mcp-config` files. `HOME` is your real one, passed by name. So every workflow agent signs in with the one login Hylla itself started with.
     - Contrast: codex gets `CODEX_HOME` forced into its RunDir ([codex.rs](crates/hylla-harness/src/adapters/codex.rs)).
  6. Terminals you open in Hylla keep your `CLAUDE_CONFIG_DIR`, with a test ([shell_init.rs](app/src-tauri/src/modules/pty/shell_init.rs)). Your shell aliases work there today.
  7. `claude --help`: with `--bare`, auth is "strictly ANTHROPIC_API_KEY or apiKeyHelper … (OAuth and keychain are never read)". A profile that declares `--bare` cannot use a subscription login. The shipped claude profile does not declare it; only an old `previously_shipped` row did.
  - **not proven:**
    - that Claude Code under Hylla's floor (`--setting-sources ""`, `--strict-mcp-config`) still signs in from a non-default `CLAUDE_CONFIG_DIR`;
    - that the floor keeps that folder's own CLAUDE.md, skills, plugins, MCP servers and history OUT of the agent, as isolation requires (your note: "Each profile has its own CLAUDE.md, skills, commands, MCP servers and history").
    - Needs one live check, like `crates/hylla-runtime/tests/claude_floor_live.rs`, read with `/status`.
- **Options:**
  - **a** One account per Hylla launch, no code.
    - *Means:* add `CLAUDE_CONFIG_DIR` to the claude profile's `env_names`; start Hylla with it set.
    - *Costs:* switching account means restarting Hylla. The app opened from Finder does not read `~/.zshrc`.
    - *Opens or blocks:* not per project. Fine only as a clearly labelled stopgap, plus setup docs.
  - **b** Map a name to a name (names only).
    - *Means:* a profile declares "the agent's `CLAUDE_CONFIG_DIR` = my `CLAUDE_WORK_DIR`". Two profiles, `claude-work` and `claude-personal`; each project's route picks one.
    - *Costs:* one name-to-name map field on the profile. You still export every folder variable into Hylla's environment, the same path API keys use today.
    - *Opens or blocks:* keeps DL-164 whole; adds no compiled name list; works for any harness and for `GH_CONFIG_DIR`. Still has a's launch-environment problem.
  - **c** Store a folder path for a short list of account-folder names.
    - *Means:* allow a stored value for listed, non-secret names only (`CLAUDE_CONFIG_DIR`, `GH_CONFIG_DIR`), like the DL-387 item 4 list. The value must be an existing folder; anything else is still refused. Set globally or per project in YOUR local settings.db, never in `.hylla/`.
    - *Costs:* a ruling amending DL-164 for these names (yours, like DL-387). A compiled name list and a small check.
    - *Opens or blocks:* you pick the account in project settings; no restart, no shell setup.
  - **d** A typed account field the claude adapter turns into `CLAUDE_CONFIG_DIR`.
    - *Means:* like codex's `CODEX_HOME`, but pointing at your account folder.
    - *Costs:* compiled Claude-only code, which DL-417 says goes when user-built translation lands.
    - *Opens or blocks:* same result as c, with more fixed code. Not recommended.
  - Every option except a needs a project record ([P1](#p1)) and DL-483 scopes for the per-project half.
- **Debaters (2026-10-06):** a code reader found the facts and proposed c; two separate agents then argued it, and they split.
  - Foundation seat: **b**. No compiled list, no amended ruling.
  - Person seat: **c**, agreeing with the code reader. A folder path is not a secret, and a desktop app never sees your shell exports.
  - The Path seat was not run.
- **Rec:** not one yet. b or c is yours to pick; **a** as a labelled stopgap until projects exist. Run the live check first, whichever you pick.
- **Needs you:** b or c. c amends DL-164, which only you can do (DL-387 item 4 was yours too).
- **Also open:**
  - how an account folder sits with each agent's RunDir: the folder supplies the login, Hylla's floor still supplies settings and MCP (SPEC INV-200);
  - subscription or API key per project.
  - your own terminals are sandboxed by default (DL-621 item 4). Valv's proposed floor starts them with a clean env and `zsh -f` (valv's notes), so code fact 6 would no longer hold. The account folder then comes from b or c, passed to valv's launcher ([K9](#k9)). Inferred.
- **Docs owed:** the user docs on projects explain work and personal accounts this way, once a shape is chosen.
- **Related:** [P1](#p1), [P11](#p11), [T5](#t5) (a terminal's project), [B18](#b18) (a per-project GitHub identity via `GH_CONFIG_DIR`); DEFERRED UB2 (a `CLAUDE_CONFIG_DIR` leak, anthropics/claude-code#3833), [P13](#p13) (a route's address and model).
- **Your answer so far:** raised by you 2026-10-06: "a simple agent env var prefix which we should have built into all workflow agents calls already... we will need to confirm that". Confirmed: not built. No answer yet.
- **Card:** none yet.
- **Unblocks:** work and personal projects on one Mac, each agent on the right account and rate limit.
- **Depends on:** [K2](#k2) — every call that uses a held secret passes through valv (DL-622 item 1); if valv holds the Claude sign-in, options b and c point at a login valv holds, not a folder.
- **Depends on:** [K8](#k8) — valv's proposed floor starts terminals with a clean env (valv's notes; terminals sandboxed by default, DL-621 item 4, DL-624 item 6), so code fact 6 would stop holding [inferred].
- **Depends on:** [P13](#p13) — DL-623 item 2 rules a declared prefix on the harness call, the natural carrier for a per-project CLAUDE_CONFIG_DIR; code fact 4 says no prefix can be declared today.
- **Depends on:** [T5](#t5) — a terminal's Claude account folder follows its project, which T5 decides.
- **Shapes:** [B18](#b18)

<a id="p13"></a>
### P13 · Native agent routing: addresses, models and pickers

- **In short:** What is asked: answered (DL-623 item 2). Hylla builds its own model-routing channel, modelled on opencodex (github.com/lidge-jun/opencodex).
  - **Your answer (card 0ed8797b, item 3):** "we build the hylla version of the (https://github.com/lidge-jun/opencodex) … we state in our docs that user's must comply with docs and terms on their own … mvp, the only harness is claude code … the same idea is beyond just open and anthropic!"
  - **What it is (DL-623 item 2):**
    - A prefix on the Claude Code call, plus suffixes for tools.
    - You switch fast, or give agents the model and harness you want.
    - The ChatGPT sign-in route is included.
    - The channel is general, beyond OpenAI and Anthropic. Nothing hardcodes a provider.
    - Users follow each endpoint's terms themselves. The docs and the README say so plainly.
    - The MVP harness stays Claude Code only (DL-417).
  - **Credit:** if Hylla takes any idea from opencodex, check its licence first, then credit it (DL-593, DL-594). Its licence is not checked yet.
  - **opencodex is a temporary tool on your machine, not a Hylla dependency.** Hylla learns from it and from OrcaRouter, and depends on neither.
  - **What Hylla's channel must do better (your words on card 0ba2de31, relayed by orch):** opencodex's known costs are "things we need to improve upon when adapting and making the similar, but hylla version". So Hylla's channel must:
    - choose a model per session, and never write your global settings for it;
    - keep tool search working on routed models;
    - use prompt caching where the provider supports it;
    - not resend the whole conversation for each subagent;
    - keep declared model names (aliases) working when a provider retires a model;
    - set up provider choice and sign-in on one smooth Settings screen in the app, never through numbered prompts on a command line. Your words: "hylla WILL not do it from cli as hylla is a full app! but our settings menu for this stuff needs to be smooth and seamless!"
  - **Also required, from orch's Risks on card 0ba2de31 (not yet confirmed by you):**
    - use no CA intercept: it never reads TLS traffic through a local certificate;
    - authenticate its local port, so no other local process can use it;
    - leave tokens to valv: valv holds them (DL-624).
  - **A tension for the walkthrough:** "no CA intercept" here, against valv's local-CA item ([K8](#k8)): valv may need a local CA to read non-model HTTPS bodies and to keep Remote Control beside valv. Both are named in section [K](#sec-k)'s walkthrough list.
  - The question before your answer is kept below for the record.
  - Ruled: routing is native to Hylla, not valv's (DL-621 item 2). Your words: the routing ideas in your guide (the OpenRouter guide, `.hylla/attachments/OpenRouter Claude Code Guide.md`: API endpoints, model pickers, Codex sign-in in Claude Code) become "a native part of hylla, it is NOT a valv concern".
  - Valv is not a router. It sits after routing and puts the key in as the call leaves ([K2](#k2), DL-622 item 1).
  - DL-417 item 1: "Claude Code can run OpenAI models through OpenAI's own sign-in, which covers that need."
  - Today: a profile can store a base URL (`api_base_url`) and Hylla reads it in. A keyword search (`rg`) finds no adapter that applies it (not proven). The shipped Claude Code profile uses your subscription, with no base URL ([harness_profiles.json](crates/hylla-settings/seed/harness_profiles.json)).
  - OpenRouter has two addresses (vendor docs, checked 2026-10-11):
    - `https://openrouter.ai/api`: Anthropic's format, for Claude Code;
    - `https://openrouter.ai/api/v1`: OpenAI-compatible, for the direct route (DL-478).
  - OpenRouter guarantees Claude Code only with Anthropic's own models. Card bfd9af8b's 8 working runs used DeepSeek.
  - OpenRouter documents its provider pin (DL-389, DL-493 item 3) for Chat Completions only. On Claude Code's address it is unchecked.
  - "Sign in with ChatGPT" needs a registered app. Plan use is for "open-source tools and personal projects that run locally"; paid or hosted apps join a waitlist; "a successful identity sign-in alone does not grant permission to use the user's ChatGPT plan" (OpenAI cookbook). The terms page itself refused the fetch (403).
  - Your guide's road reuses `codex login` through OpenCodex. That is not the registered flow. Under DL-623 item 2, users follow the endpoint's terms themselves, and the docs say so.
  - Example: your summary agents keep your Claude subscription; a test route points Claude Code at OpenRouter, with a model you pick in Settings.
- **Words used:**
  - *routing*: choosing the address and model an agent call goes to.
  - *picker*: a Settings control listing your declared addresses and models.
  - *translator*: code that rewrites Anthropic's format into OpenAI's.
  - *registered app*: an app OpenAI gave its own client id for "Sign in with ChatGPT".
- **Ruled:**
  - Hylla builds its own routing channel, modelled on opencodex, ChatGPT sign-in included; users follow each endpoint's terms, and the docs and README say so (DL-623 item 2).
  - Routing is Hylla's own, not valv's (DL-621 item 2).
  - MVP is Claude Code only, proven (DL-417).
  - Shipped defaults route OpenRouter only to US-based providers on US servers; the provider allow-list is a setting (DL-493 item 3).
  - Hardcoded Claude Code conversions go when user-built translation lands, after MVP (DL-417 item 2).
  - HYLLA §1: "Hylla builds NO LLM infrastructure."
- **Options:** kept for the record. Your answer is closest to b, with the terms check replaced by "users follow each endpoint's terms" (DL-623 item 2).
  - **a** Declared addresses and models at MVP; no translator.
    - **Not chosen (DL-623 item 2):** the ChatGPT sign-in route does not wait for a terms check.
    - *Means:* each route declares its address and model; Hylla applies them and shows them in a picker. Claude Code reaches Anthropic or any Anthropic-format address. Shipped defaults stay on your subscription.
    - *Costs:* applying `api_base_url` (a compiled Claude Code conversion until DL-417 item 2); a picker in Settings.
    - *Opens or blocks:* the same mechanism points Claude Code at valv ([K4](#k4)), so valv needs it anyway. DL-417 item 1's OpenAI sentence is not met at MVP.
  - **b** a, plus OpenAI models in Claude Code through your ChatGPT sign-in, at MVP.
    - **Chosen, in your form (DL-623 item 2):** a general channel, modelled on opencodex; users own the terms.
    - *Means:* Hylla registers as a "Sign in with ChatGPT" app and translates Claude Code's calls into OpenAI's format.
    - *Costs:* a translator inside Hylla, which you would have to rule is not "LLM infrastructure"; a first-hand terms read; OpenAI's registration or waitlist; a third format for valv ([K6](#k6)).
    - *Opens or blocks:* meets DL-417 item 1. Account risk until the terms are read.
  - **c** No routing at MVP.
    - **Not chosen (DL-623 item 2).**
    - *Means:* Claude Code talks only to Anthropic; a declared base URL is refused loudly until routing is built.
    - *Costs:* none now.
    - *Opens or blocks:* valv must set Claude Code's address some other way ([K4](#k4)).
- **Debaters:** not debated yet.
- **Rec: your answer.** Hylla builds its own routing channel, modelled on opencodex, ChatGPT sign-in included; users follow each endpoint's terms; the MVP harness is Claude Code only. The channel meets the eight requirements above, and Hylla depends on neither opencodex nor OrcaRouter.
  - *Why:* your words (DL-623 item 2; card 0ba2de31). The planner's earlier Rec a is withdrawn.
- **For orch (a clash, not a question):** your words "we build the channel and infrastructure" against HYLLA §1, "Hylla builds NO LLM infrastructure". DL-623 names no amendment of HYLLA §1. An opencodex-style channel translates formats (b's translator).
- **Missing to decide:**
  - opencodex's licence, and the credit, before any idea is taken from it (DL-593, DL-594);
  - "no CA intercept" for the channel against valv's local CA ([K8](#k8)): settle both together in the walkthrough;
  - each requirement above needs a test seen failing first; none is built or proven;
  - the evidence for the requirements: orch's session workflow journal (wf_77b76b0d-33d) and orch's read of the opencodex source; neither is in this repository;
  - the shape of the prefix and the tool suffixes, as a declared, user-editable definition (HYLLA §1: hardcode nothing);
  - the terms notice in the docs and README;
  - where a route declares Claude Code's tier names (`ANTHROPIC_DEFAULT_*_MODEL`): auto mode asked for `claude-sonnet-5` "no matter what --model says" (card bfd9af8b);
  - DEFERRED UB4 still says "unsupported/unknown";
  - probe first: "no adapter applies `api_base_url`" rests on `rg` alone (HYLLA §12).
- **Card:** e1219b8e; 0ed8797b item 3 (answered); 0ba2de31 (the channel's requirements).
- **Unblocks:** how every agent call picks its address and model; pointing Claude Code at valv.
- **Note:** [P12](#p12) code fact 4 — no harness prefix can be declared today, and the claude adapter refuses an unvouched program word; the channel's prefix must clear both.
- **Shapes:** [K2](#k2), [K4](#k4), [K6](#k6), [A7](#a7), [P12](#p12), [U1](#u1)

---

<a id="sec-l"></a>
## L · Levels and reach

- **In short:** What is asked: context: section L, what a level is and how an agent's reach is enforced.
  - This section is about which cards an orchestrator agent may see and change.
  - Your rule: an orchestrator works only at its own level and the levels below it, never a sibling's (DL-438 item 1).
  - 'Level' has no meaning yet, so that rule cannot be built.
  - 5 decisions. Read **L1** first: it says what a level is. You already answered **a** (project › branch), not the Rec c.
  - L2 and L4 answered 2026-10-30: by default an agent acts on everything below its level, across branches. The project's top agent works across the project's branches. Users change reach in workflows and settings; lagom enforces what they declare.
  - Still open: L1's side questions and L5 point 5 (who approves a new orchestrator).
  - L3 is a build question: where the check sits in code. You answer it only if you disagree with the recommendation.
  - Example: orch-ka-1 on branch work/ka must not read cards on work/pf.
- **Words used:**
  - *level*: one step in a tree of places on the board, e.g. a project or a branch.
  - *reach*: which cards an agent may read and change.
  - *orchestrator*: the agent that plans and hands out work, e.g. orch-main-1.
  - *lagom*: Hylla's tool that fixes what an agent may do.

<a id="l1"></a>
### L1 · What a level is

- **In short:** What is asked: you already chose a (project › branch). Still open: keep a or switch to the recommended c, plus three side questions (Tillsyn meaning, narrow-only hand-down, keep the word 'level').
  - You chose **a** (project › branch). Our recommendation (Rec) is **c**. This box now asks two things:
    1. Keep **a**, or switch to **c**?
    2. Answer three side questions (below).
  - Why it matters: the rule 'an orchestrator only sees its own level and below' (DL-438 item 1) cannot be built until 'level' means something.
  - Example: project hylla → branch work/ka → card 'fix paste' with 3 sub-cards. Which of these is a level?
  - Today there are no levels at all. The code says so: the board's access check (reach()) 'deliberately holds no level of its own, because levels are not yet designed'.
  - Side questions (yes / no each, cards 1-yes to 3-no; Rec: yes to all three):
    1. Does 'the way Tillsyn did it' mean Go Tillsyn's tree shape, without its approve-and-lease steps?
    2. May access handed down only get narrower, never wider? (Tillsyn practice. Not in DL-438.)
    3. Keep the word 'level'? Ingest already uses 'level' for something else (DL-348 item 2). Rec: say 'board level' in code; show a path line like 'hylla › work/ka › fix paste' on screen.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *Rec*: the recommendation. All three designer agents chose c.
  - *level*: one step in a tree of places on the board. An orchestrator owns one step and everything under it.
  - *reach*: Which cards an agent may read and change.
  - *orch-main-1 / orch-ka-1*: example orchestrator names: one on main, one on branch work/ka.
  - *per-card pin*: today a workflow agent is locked to one card. It can touch only that card.
  - *card subtree*: One card and every card nested under it (its sub-cards, their sub-cards, and so on).
  - *sub-project*: A project inside another project, e.g. the app/ folder as its own project inside hylla. Boards per sub-project are in the MVP bar (DL-403 item 11).
  - *lagom*: Hylla's own permission package. It cuts down which tools an agent sees and fixes some of their arguments so the agent cannot change them.
  - *lagom ceiling*: the most a role may ever do, written in Hylla's permission package (lagom). It can be narrowed, never widened.
  - *Tillsyn*: Your earlier board tool. The Go version (built) had levels. A later Rust plan dropped them. It stayed a plan and was folded into Hylla six days later.
  - *the way Tillsyn did it*: DL-438's words. In Go Tillsyn a level was a node in a tree (project, branch, phase, card, subtask). Access to a node covered it and everything under it.
  - *Go ancestor walk*: how Go Tillsyn checked that access. For a card, it listed the project and every card above the card (its ancestors). An agent holding any of them could touch the card.
  - *clash C2, C3*: two of the clashes between rulings found in the research notes (hylla-rulings §4). C2: 'level' means two things. C3: DL-209 says Tillsyn is never a design reference, but DL-438 points at it.
  - *path line*: A line above the board showing where you are, e.g. 'hylla › work/ka › fix paste'.
- **Ruled:** "reads and writes the cards of its own level and the levels below it, and no others … enforced by lagom" (DL-438 item 1).
- **Code:** `reach()` "level of its own, because levels are not yet designed" ([card.rs](crates/hylla-mcp/src/tools/card.rs)).
- **Options:** **a** project › branch · **b** one card and its sub-cards only (card subtree) · **c** project › sub-project › branch › one card and its sub-cards; these four steps are fixed; the most each step may do is a limit you write in Hylla's permission package (lagom ceiling) · **d** c, plus kinds of level you name yourself, e.g. 'phase'.
  - **a** → changes [L4](#l4)
  - **b** → changes [L2](#l2), [L4](#l4), [L5](#l5)
  - *Means (a, YOUR ANSWER):* Two steps only. orch-main-1 owns the project. orch-ka-1 owns branch work/ka.
  - *Costs (a):* No source gives a size; it has the fewest steps. The narrowest you can give an orchestrator is a whole branch.
  - *Opens or blocks (a):* Blocks 'give an agent just this card and its sub-cards' (your April 2026 Tillsyn note: 'the drop, not the project'). L4 then needs its own answer (answered 2026-10-30: nesting defines default reach). Today's lock of a workflow agent to one card (per-card pin) stays a separate rule.
  - *Means (b):* A level is any card plus the cards under it. Projects and branches are not levels.
  - *Costs (b):* 'One orchestrator per branch' (DL-438 item 2) has no level to stand on.
  - *Opens or blocks (b):* L2 and L4 stop making sense. L5 point 1 (the level comes from the terminal's folder) stops working.
  - *Means (c, Rec):* Four steps in a fixed order: project › sub-project › branch › card. A builder can be given just 'fix paste' and its sub-cards.
  - *Costs (c):* Most to build (research says medium). Touches six parts of Hylla: the agent tools, the command line, the agent runner, the board store, settings and the permission package (hylla-mcp, hylla-cli, hylla-harness, hylla-work, hylla-settings, lagom).
  - *Opens or blocks (c):* Fits one orchestrator per branch and boards per sub-project (DL-403 item 11). Today's lock of a workflow agent to one card (per-card pin) becomes the smallest level. L4 is then answered by itself.
  - *Means (d):* Same as c. You may also name your own kinds of level, e.g. 'phase', instead of only the four fixed steps.
  - *Costs (d):* A list of kinds to build and keep up. Gains only the names.
  - *Opens or blocks (d):* Fits 'Hylla hardcodes nothing' (DL-402). Not tested.
  - **1-yes** 'The way Tillsyn did it' means Go Tillsyn's tree, without its approve-and-lease steps.
    - *Means:* Side question 1. A level is a place in a tree, and access to it covers everything under it. Go Tillsyn's list of levels written into its code, and its approve-and-lease steps, are not copied.
    - *Costs:* None found; this is how the file already reads DL-438.
    - *Opens or blocks:* L5 point 5 (who approves an orchestrator) stays a separate question.
  - **1-no** It means something else.
    - *Means:* Side question 1. You meant another part of Tillsyn too, for example its approve-and-lease steps, or the later Rust plan.
    - *Costs:* Write what you meant in the comment field. The levels design waits for it.
    - *Opens or blocks:* May reopen L5 point 5.
  - **2-yes** Access handed down may only get narrower.
    - *Means:* Side question 2. An agent can give a sub-agent the same reach or less, never more than it has itself.
    - *Costs:* An agent that later needs more must ask the level above, or you.
    - *Opens or blocks:* Matches Hylla's permission package (lagom), which already only narrows what an agent may do (HYLLA §1). Needs a short new ruling, since DL-438 does not say it.
  - **2-no** Access handed down may also get wider.
    - *Means:* Side question 2. An agent could give a sub-agent more reach than it has.
    - *Costs:* Needs a new rule for who may widen, and when. The permission package (lagom) has no way to widen today.
    - *Opens or blocks:* An agent could pass on reach you never gave it.
  - **3-yes** Keep the word 'level', said 'board level' in code.
    - *Means:* Side question 3. On screen, a path line like 'hylla › work/ka › fix paste'. In code and docs, 'board level'.
    - *Costs:* Two meanings of 'level' in Hylla (ingest already has one, DL-348 item 2), kept apart by the word 'board'.
    - *Opens or blocks:* Keeps DL-438's own word.
  - **3-no** Pick another word.
    - *Means:* Side question 3. A new word for a level, e.g. 'tier' or 'scope'.
    - *Costs:* DL-438 and this plan say 'level'; both would need the new word. Choose 3-no, then write the word in the comment field.
    - *Opens or blocks:* No clash with ingest's 'level'.
- **Debaters:** All three reviewers agree: c.
- **Rec: c + 1-yes + 2-yes + 3-yes.** You chose a (project › branch). The writers still recommend c (project › sub-project › branch › card), because only c gives a sub-project, and one card with its sub-cards, a level of their own. Side questions: 'the way Tillsyn did it' = Go Tillsyn's tree, without its approve-and-lease steps; access handed down only narrows; keep the word 'level', said 'board level' in code, with a path line on screen. ('Level' already means something else in ingest, a code unit's dependency level, DL-348 item 2. The research notes list these two meanings as clash C2.)
  - *Why:* only c has a place for sub-projects, one orchestrator per branch, AND one card and its sub-cards. Foundation, Path and Person all chose c. It drops Go Tillsyn's approve-and-lease steps, which you called 'overbuilt for a single-user app — repeatedly proved brittle'. c limits reads too, because DL-438 says 'reads and writes'. 1-yes: only Go Tillsyn had levels, and you called its approval steps brittle. 2-yes: lagom already only narrows, so a hand-down that widens would need a new mechanism; Tillsyn worked this way too (Tillsyn D3). 3-yes: keeps DL-438's word, and 'board level' keeps it apart from ingest's level.
- **Needs you — which Tillsyn DL-438 means (side question 1).** DL-438 item 1: "Levels are constrained the way Tillsyn did it". Only the Go Tillsyn had levels ([C] §3 item 2). This file reads it as: to check a card, list the card's project and every card above it; an agent may touch the card if it holds one of them (Go Tillsyn's 'ancestor walk'). Not copied: Go Tillsyn's fixed list of level kinds and its approve-and-lease steps (Tillsyn D3). (DL-209 also says Tillsyn is never a design reference; the research notes list that clash as C3.) Answer with 1-yes or 1-no.
- **Tillsyn:** Go Tillsyn's level kinds were fixed in its code (a compiled list); removing levels "broke narrowing" (Tillsyn D3).
- **Your answer so far:** You chose a (2026-10-03 01:01). It differs from the Rec c in two ways. First, it has no sub-project step. Your L4 answer (2026-10-30) still puts a nested project below its parent by default: hierarchy and nesting define default reach. Second, it has no card step, so an orchestrator cannot be limited to one card and its sub-cards; the narrowest it can get is a whole branch. Project and branch, the two steps a keeps, are the same in both.
- **Missing to decide:** nothing beyond your answers above (keep a or switch to c; the three side questions).
- **Card:** `fe2f05f2` point 1.
- **Unblocks:** Wave 2, the one data step: levels stored with each project and branch. Wave 3 then locks agents to them.
- **Depends on:** [P6](#p6) — P6 b ('you meant something else') may change what a level is.
- **Depends on:** DL-624 item 3 — valv also uses 'level' (one step of a declared key chain, [K9](#k9)) and lists 'project' and 'level' as separate places; weigh this third meaning in side question 3.
- **Shapes:** [L2](#l2), [L3](#l3), [L4](#l4), [L5](#l5), [B10](#b10), [K9](#k9), [F8](#f8), [B11](#b11)

<a id="l2"></a>
### L2 · Is `main` above the branches?

- **In short:** What is asked: can orch-main-1 (on main) read and change the cards of the branch boards, or only main's own cards?
  - **Answered 2026-10-30:** by default, yes, and it is meant to be flexible.
    - The project's top agent works across the project's branches by default.
    - The user may choose its name and change its reach per project.
    - The user declares this in workflows and in the declared .hylla project and local JSON settings.
    - Lagom enforces the declaration.
    - Whether that top agent sits on main or on a project root is engineering, when the granted reach is identical.
  - Is the main board ABOVE the branch boards, or BESIDE them?
  - Example: orch-main-1 runs on main. orch-ka-1 runs on branch work/ka. Can orch-main-1 read and change work/ka's cards?
  - Two of your rulings pull apart. DL-438 item 2 ('one at the main or bare root, then one per git branch') reads as main on top. DL-423 item 6 (a board query 'never returns another project's or branch's content') reads as main seeing only main.
  - How this fits your L1 choice (project › branch): with a here, main is the project step. With b here, the project step is a new place above main.
  - Left alone: nobody can build what orch-main-1 may see.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *main*: the git branch where finished work lives.
  - *bare root*: the top folder when a repo uses worktrees. Each lane is a folder under it.
  - *branch board*: The cards for one git branch, e.g. the cards for the lane on work/ka.
  - *query*: one read of the board.
  - *scope*: The filter a query runs under: which project and which branch.
  - *project root level*: a level above every branch, including main.
- **Ruled, and they clash (clash C8):** "one at the main or bare root, then one per git branch" (DL-438 item 2) · a board query "never returns another project's or branch's content" (DL-423 item 6).
- **Options:** **a** main is above the branches (the top, or root, level); one read of the board still returns one branch only · **b** main sits beside the branches, as one more branch.
  - *Means (a, Rec):* main is above the branches. orch-main-1 may read and change cards on any branch. Each read still names one branch, e.g. 'show me work/ka'.
  - *Costs (a):* A new ruling saying both rulings hold: DL-423 limits what one read returns; DL-438 limits which reads a caller may make. Main itself is the top step, so no extra step is needed.
  - *Opens or blocks (a):* Two sibling branches can pass work through main (L5 point 3).
  - *Means (b):* main is beside the branches: just one more branch. orch-main-1 sees only main.
  - *Costs (b):* Something above all branches is still needed to pass work between them, so a separate 'project root' level must be built. DL-438 treats 'main or bare root' as one place; b splits it in two.
  - *Opens or blocks (b):* Keeps DL-423 item 6 word for word.
- **Debaters:** All three reviewers agree: a. DL-423 limits what one read returns; DL-438 decides which branches a caller may read at all.
- **Rec: a.** main is above the branches: orch-main-1 may read and change any branch's cards, one branch per read. A new ruling (DL) cites both DL-438 item 2 and DL-423 item 6.
  - *Why:* all three designers chose a. The two rulings answer different questions, so both can hold.
- **Your answer so far:** 2026-10-30 (card q-code-changes-projects-share-2026-10-30), your words: "by default, yes, but it is meant to be flexible."
  - The project's top agent works across the project's branches by default.
  - The user may choose its name and change its reach per project, in workflows and in the declared .hylla project and local JSON settings.
  - Lagom enforces the declaration.
  - This takes a as the default. Main versus a project root (a or b) stays engineering when the granted reach is identical.
  - DL-423 item 6 still limits what one read returns; DL-438 limits which reads a caller may make.
- **Needs you:** nothing more here.
- **Missing to decide:** nothing for you. DL-752 item 5 records this answer; DL-423 item 6 still limits what one read returns (DL-752 item 6). Not designed: the declaration fields for the top agent's name and reach.
- **Card:** `d53ad635`.
- **Unblocks:** Wave 2, the one data step: whether orch-main-1 may read and change the branch boards.
- **Note:** ruled [L5](#l5) 3a, [I4](#i4) 3a, reach() in [L3](#l3), [B2](#b2)'s one board on main and [K9](#k9)'s chain all assume an answer here.
- **Shapes:** [L5](#l5), [L3](#l3)

<a id="l3"></a>
### L3 · Where reach is enforced

- **In short:** What is asked: where does the 'own level and below' check sit: in Hylla's permission package (lagom) plus a check in the board code (a, Rec), in lagom only (b), or a new 'this card and everything under it' (subtree) rule inside lagom (c)?
  - When an agent reads or writes a card, what refuses it if the card is outside its level?
  - Example: orch-ka-1 asks for a card on work/pf. Something must say no.
  - Your constitution: banning tool names is not a wall. The wall is lagom plus fixed arguments (HYLLA.md §1).
  - Today 4 board reads apply no project or branch filter (run_board_get and sources_into in card.rs; two reads in Board::read, board_channel.rs). They are safe only because there is one board.
  - **You need not answer** unless you disagree with the Rec. Note: your L1 answer a (no card levels) makes b workable too.
  - Left alone: an agent can read cards outside its level, which DL-438 calls broken.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *lagom*: Hylla's permission package. It hides tools and fixes some arguments so the agent cannot change them.
  - *board-code check*: the board code itself looks at every read and write and refuses what is out of reach.
  - *subtree*: a card plus every card under it.
  - *reach()*: The one function in the board tools that decides which card a caller may touch. Every card write already goes through it.
  - *lagom pin*: lagom fixes an argument, e.g. project = hylla, so the agent cannot change it.
  - *unscoped read*: A board read with no project or branch filter: it returns everything.
  - *ProjectBinding*: A proposed new record saying 'this agent: project X, level Y, agent id Z'. It does not exist yet. Today's AuthorityBinding holds one artifact and branch only, for code reads.
  - *typed handle board_for(project, branch_set)*: The only way code may open the board, and it must be given a project and branches. A read without them will not compile.
- **Ruled:** "deny-by-name is NOT a capability boundary; the lagom seal plus pinned branch/snapshot args is" (HYLLA §1).
- **Code:** four reads with no scope, all in hylla-mcp:
  - `run_board_get` (a `NodeQuery`) and `sources_into` (an `EdgeQuery` with only `to` set), in [card.rs](crates/hylla-mcp/src/tools/card.rs);
  - the card query and `edges(EdgeQuery::default())` in `Board::read`, in [board_channel.rs](crates/hylla-mcp/src/board_channel.rs).
  - Every hylla-work and fe-api read sets `scope: Some(...)`. Today work.db holds one artifact (`hylla.work@main`), so these become wrong once boards share a file or a scope.
- **Options:** **a** the permission package (lagom) locks each agent's project, level and id, and the board's access check (reach()) runs on every read and write; the lock is a new record (ProjectBinding) beside today's (AuthorityBinding) · **b** the permission package (lagom) only; it cannot say 'this card and everything under it' · **c** teach lagom 'this card and everything under it' (medium to large).
  - **b** → changes [L1](#l1)
  - *Means (a, Rec):* lagom locks each agent to a project, a level and its id. The board code refuses any card outside that level. The code can open the board only by naming a project and branch; a test proves an unfiltered read will not compile. The author of a write comes from the lock, not from what the agent types.
  - *Costs (a):* Medium (research). Fix the 4 unfiltered reads; add one new lock record.
  - *Opens or blocks (a):* Two checks, not one. The same check serves recipient reach (I4) and link-following (F5).
  - *Means (b):* The permission package (lagom) only: no check in the board code; only the values lagom fixes so the agent cannot change them.
  - *Costs (b):* The permission package (lagom) cannot say 'this card and everything under it' (claimed on card c31ba9cc, not re-checked).
  - *Opens or blocks (b):* Card levels (L1 c or d) become impossible. Your L1 answer a still works.
  - *Means (c):* Teach the permission package (lagom) a new rule: 'this card and everything under it'.
  - *Costs (c):* Medium to large: all of a, plus a change to lagom, a new lagom release, and moving Hylla to that release. We own lagom (DL-307), so it is allowed.
  - *Opens or blocks (c):* The whole check lives in lagom.
- **Debaters:** All three reviewers agree: a. Path and Person add: code may open the board only by naming a project and its branches (a typed handle, board_for(project, branch_set)); a test tries to write a read with no filter, and it must fail to compile.
- **Rec: a + the handle.** The permission package (lagom) locks each agent to its project, level and id. The board code refuses any card outside that level. Code can open the board only by naming a project and branch (the handle). Who wrote a card comes from that lock, never from what the agent types.
  - *Why:* all three designers chose a, and it matches the constitution's 'pinned arguments' rule. Path and Person added the handle so an unfiltered read cannot be written by accident.
- **Tillsyn:** Tillsyn limited writes to one place (scoped), never reads ([PL] §6.C).
- **Missing to decide:** locking an agent in a Hylla terminal needs I7, and I7 needs a test first (does Claude Code's --mcp-config work with the channel on? Not proven).
- **Card:** `8b5adad3` (earlier draft's L3).
- **Unblocks:** Wave 3, Rust lane A: levels and agent locks, after the `--mcp-config` test.
- **Depends on:** [L2](#l2) — answered 2026-10-30 (a by default, declared per project): it splits 'which reads a caller may make' (DL-438) from 'what one read returns' (DL-423); reach() enforces that split and reads the declared reach.
- **Depends on:** [L4](#l4) — answered 2026-10-30: the access check follows the hierarchy and nesting by default, across branches, and applies the reach declared in workflows and settings.
- **Depends on:** [B1](#b1) — with one file per project (B1 a) the four unscoped reads leak across projects; under b or c, separation rests on the board_for handle.
- **Depends on:** [U2](#u2) — answered 2026-10-30: users choose shards and separate stores. Which artifacts a project-locked agent may read is an access rule, never a side effect of where a store sits; a link or shared store never grants access. Today's AuthorityBinding holds one artifact and branch.
- **Depends on:** [T1](#t1) — agents list and kill terminals over MCP (DL-429 item 5); which ones they may see or kill is a reach question.
- **Shapes:** [F5](#f5), [I4](#i4), [K9](#k9), [B3](#b3), [U7](#u7), [A7](#a7)

<a id="l4"></a>
### L4 · Does a parent project reach its children?

- **In short:** What is asked: can a parent project's orchestrator read and change its sub-projects' cards (yes), or must it ask the sub-project's orchestrator with @ (no)?
  - **Answered 2026-10-30:** yes, by default.
    - Hierarchy and nesting define default reach.
    - An agent may act on everything below its level, across branches.
    - Users can change that reach in workflows and settings. Lagom enforces what they declare.
    - A child project does not need a separate grant by default.
    - A single query's scope and access enforcement stay separate concerns. A link or a shared store never grants access.
  - Example: hylla is the parent. app/ is a sub-project with its own board. orch-main-1 may move a card on app/'s board, unless a declaration narrows its reach.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *sub-project*: a project inside another, e.g. app/ inside hylla.
  - *parent link*: a stored note saying 'app/ belongs to hylla'. Proposed in P3 (filled from folder nesting); not built.
  - *@ message*: a message to one named agent, e.g. '@orch-app-1 please look'.
  - *bell*: the notification list.
- **Ruled:** "its own level and the levels below it" (DL-438 item 1).
- **Options:** **a** yes: the parent's orchestrator reads and writes its sub-projects' cards · **b** no: it asks the sub-project's orchestrator with an @ message.
  - *Means (a, Rec):* orch-main-1 sees and changes app/'s cards, like its own branches.
  - *Costs (a):* With your L1 a, the access check must also follow the parent link.
  - *Opens or blocks (a):* One orchestrator can steer the whole project tree. Search and the bell include sub-projects.
  - *Means (b):* orch-main-1 cannot see app/'s cards. It writes '@orch-app-1 …'.
  - *Costs (b):* Every cross-project task is a message and a wait.
  - *Opens or blocks (b):* Each sub-project is sealed off. Fits your L1 a with no extra build.
- **Debaters:** All three reviewers agree: a (they assumed L1 c).
- **Rec: a.** A parent project's orchestrator reads and writes its sub-projects' cards. Your answer takes a as the default.
  - *Why:* all three designers chose a, so one orchestrator can steer a whole project tree. a costs one extra check that follows the parent link ([L1](#l1)).
- **Needs you:** nothing more here.
- **Your answer so far:** 2026-10-30 (card q-code-changes-projects-share-2026-10-30), your words: "DEFAULT, we have the level system... an orch at the top can do that for EVERYTHING below it, no matter the branch... users set the behavior through workflows."
  - Hierarchy and nesting define default reach: an agent may act on everything below its level, across branches.
  - Users can change that reach in workflows and settings; lagom enforces what they declare.
  - b (ask with @) remains possible only as a user declaration, never the default.
- **Missing to decide:** nothing for you. DL-752 item 6 records this answer: users may narrow or widen reach by declaration. Not designed: how deep sub-projects may nest (DL-403 item 11 wants them; nothing defines them), and the declaration fields that change reach.
- **Card:** `8b5adad3`.
- **Unblocks:** Wave 3, Rust lane A: whether a parent project's orchestrator reaches its sub-projects' cards.
- **Shapes:** [L3](#l3)

<a id="l5"></a>
### L5 · An agent's level, and who approves it (board Q24 points 2-5, plus one)

- **In short:** What is asked: five rules: (1) who sets an agent's level, (2) may it read one level up, (3) can sibling branches see each other, (4) are you above every level, (5) who approves a new orchestrator.
  - Each point has two options, a and b. The Rec is a on every point.
  - Points 1-4 are board question Q24's points 2-5, still unanswered. Point 5 is not on Q24: it comes from an earlier draft and the Tillsyn comparison.
  - Example: you open a terminal in lanes/wt-ka (branch work/ka) and start Claude Code. What may it see? Did you approve it?
  - Your rule: broken if an orchestrator reads or writes above its level or in a sibling's (DL-438).
  - 1. Who sets the level? 1a the terminal's folder and branch · 1b the orchestrator above.
  - 2. May an agent read one level up? 2a no, it sends an `@` · 2b read-only, which needs a new ruling (DL-438).
  - 3. Can siblings see each other? 3a no, work goes through the level above · 3b yes, which needs a new ruling (DL-438).
  - 4. Are you above every level? 4a yes, the app has no pin · 4b no, the app sees one level at a time.
  - 5. Who approves a new orchestrator? **Needs you.** 5a starting it in a Hylla terminal is your approval · 5b an explicit yes for each one. Only one designer argued point 5.
  - Left alone: the pin (I7) has nothing to pin, and nobody knows if starting an agent needs your yes.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *sibling*: two levels with the same parent, e.g. branches work/ka and work/pf.
  - *pin*: the fixed project and level an agent runs under.
  - *unpinned*: Not limited to a level. Only you, through the app, would be.
  - *question card*: a board card that asks you something and waits.
- **Ruled:** "Broken if: an orchestrator reads or writes a card above its level or in a sibling's" (DL-438).
- **Options:**
  - **1a** The terminal's folder and branch set the level; you may narrow it before launch.
    - *Means:* A terminal in lanes/wt-ka gets level work/ka. You may narrow it before launch.
    - *Costs:* Needs the exact folder-to-project lookup (I7).
    - *Opens or blocks:* Under L1 b (a level is a card subtree) this would not work: a folder does not name a card.
  - **1b** The orchestrator one level above assigns each agent its level.
    - *Means:* Where you open the terminal does not matter. The agent above (e.g. orch-main-1) says which level the new agent gets. This is the other choice board Q24 offers.
    - *Costs:* An agent you start yourself has no level until one is assigned, so it needs an assign step.
    - *Opens or blocks:* Works under L1 a or L1 b, since it does not rely on folders.
  - **2a** No reading one level up. Upward contact is an `@`.
    - *Means:* orch-ka-1 cannot read main's cards, even to see the goal it serves. It sends '@orch-main-1 …'.
    - *Costs:* An agent sees less of why its work exists.
    - *Opens or blocks:* Keeps DL-438 as ruled. An old Tillsyn plan asked whether a planner must WRITE one level up; this says no, use @.
  - **2b** Read-only one level up.
    - *Means:* orch-ka-1 may read main's cards, never change them. The orchestrator suggested this on Q24 as useful, and said it is your rule to make.
    - *Costs:* Breaks DL-438's 'Broken if … reads … a card above its level', so it needs a new ruling from you.
    - *Opens or blocks:* An agent sees the goal its work serves without asking.
  - **3a** Siblings cannot see each other; work goes through the level above.
    - *Means:* orch-ka-1 cannot see work/pf. It asks orch-main-1.
    - *Costs:* Cross-lane work takes a hop.
    - *Opens or blocks:* Needs a level above both: the project's top agent (L2, answered 2026-10-30), on main or a project root.
  - **3b** Siblings may read each other's cards.
    - *Means:* orch-ka-1 can read work/pf's cards directly.
    - *Costs:* Breaks DL-438's 'Broken if … in a sibling's', so it needs a new ruling from you.
    - *Opens or blocks:* No hop for cross-lane work; one lane can see another's half-done state.
  - **4a** You are above every level; the app is not locked to any level (unpinned).
    - *Means:* You see and change everything. The app itself has no pin.
    - *Costs:* None found.
    - *Opens or blocks:* Q24 also asked: when teams come, do other people get levels? Not answered here.
  - **4b** The app is pinned like an agent: it shows one level at a time, the one you pick.
    - *Means:* You switch level to see another lane's cards.
    - *Costs:* You cannot see every level at once; every switch is a step.
    - *Opens or blocks:* The same rule would then fit other people when teams come.
  - **5a** Starting an orchestrator in a Hylla terminal IS your approval.
    - *Means:* No extra yes. One started outside Hylla is matched by exact folder, then you are asked once, as a question card.
    - *Costs:* An orchestrator you started by mistake runs until you stop it.
    - *Opens or blocks:* If I7 picks 'no board access outside Hylla', the outside-Hylla half of this point goes away.
  - **5b** You give an explicit yes for every orchestrator.
    - *Means:* Each new orchestrator waits for your click before it can use the board. That was the earlier draft.
    - *Costs:* A click per orchestrator. In Go Tillsyn the approve-and-lease steps were the part you called brittle, and approvals kept coming back to you.
    - *Opens or blocks:* Nothing runs on the board without your yes.
- **Rec: 1a + 2a + 3a + 4a + 5a.** The folder sets the level · no reading up · no reading a sibling · you are above every level · starting it in Hylla is your approval (point 5 **Needs you**).
  - *Why:* Foundation, Path and Person agree on points 1-4. 2a and 3a keep your 'only their level and below' as ruled (DL-438). Point 5 is Person's view alone; Foundation and Path said nothing. The reason: you starting it in a Hylla terminal already shows you meant it, and it avoids the approval steps that broke in Tillsyn.
- **Debaters:** agree on 1-4. On 5: Person as above; the earlier draft had "you approve every orchestrator"; Foundation and Path silent.
- **Would change it:** you want an explicit yes per orchestrator.
- **Tillsyn:** hand-down only narrowed; the person approved orchestrators (Tillsyn D3).
- **Missing to decide:** what happens if you narrow a level and the agent later needs more; whether other people get levels when teams come (board Q24 point 5, which is this box's point 4).
- **Card:** `fe2f05f2`.
- **On the board:** card 373fff9b items 4a-4d asked points 1-4 (was card fe2f05f2, now closed). **Answered.**
- **Answered points 1-4 (DL-534 item 7)**, your words: "4a both 4b no 4c yes, 4d yes".
  1. **You OR the orchestrator above** sets an agent's level. Not 1a alone, as the Rec said.
  2. No reading one level up (2a).
  3. Sibling branches' boards are hidden (3a).
  4. You are above every level (4a).
  - 2b and 3b are declined, so they leave "Rulings this file asks you to change".
- **Still open:** point 5, who approves a new orchestrator. **Needs you.**
- **Ownership is separate from reach — open:** does a card have an owner distinct from its author and assigned agent? Within the levels an agent can reach, whose cards may it create, move, edit or archive? Reassignment must not silently change authorship or grant access above its level or into a sibling branch.
  - [B10](#b10) covers card actions; [K8](#k8) covers approval and edit history. Decide how card-pinned and unpinned sessions receive these limits; tool visibility alone is not authority.
  - DL-636 settles recovery authority: reassign, start or restart only when the declared rules permit it; otherwise escalate to the declared agent or person. It does not settle every ownership question or grant broader read access.
- **Unblocks:** Wave 3, Rust lane A: who sets an agent's level, and who approves a new orchestrator.
- **Depends on:** [L2](#l2) — ruled 3a (siblings go through the level above) needs a level above both. L2 answered 2026-10-30: the project's top agent works across the branches by default; main or a project root is engineering when the reach is identical.
- **Depends on:** [I7](#i7) — I7 b changes this box: 1a needs I7's folder lookup, and 5a's outside-Hylla half goes away under I7 b.
- **Shapes:** [K9](#k9), [I4](#i4), [B2](#b2), [T11](#t11)

---

<a id="sec-i"></a>
## I · Identities and recipients

- **In short:** Who wrote what, agent ids and names, and structured recipients.
  - This section is about WHO is who on the board: you and each agent.
  - Each agent gets an id that never changes and a name you can set (DL-438 items 4-5).
  - You address a message through the structured recipient picker; agents use `to`. Body text never routes (DL-636). Respond / Respond all use stored recipients (DL-554 item 3).
  - Names are readable and map to UUIDs (DL-414, DL-438 items 4-5); people go by the username they chose (DL-616 item 3).
  - 8 decisions. I4 follows declared recipient and recovery rules (DL-636); I8 still needs you.
  - Read **I1** first (how a writer is stored), then I2 (what one agent is), I3 (names), I4 (recipients and recovery).
  - I5-I8 are follow-ups: headless agents, the Send button, locking an agent to its project, and retiring the shared author 'orchestrator'.
  - Example: pick the agent in To: and write 'please rebase'. Only the selected recipient receives it; the comment also records its author.
- **Words used:**
  - *UUID*: a long id that never changes, even if the name does. Names can be reused; UUIDs cannot.
  - *recipient*: the person or agent selected in To:, or named through MCP's structured `to` field. Body text does not select recipients (DL-636).
  - *headless*: an agent with no window, started by a workflow.
  - *MCP channel*: the live line Hylla uses to tell an agent something at once (DL-439).

<a id="i1"></a>
### I1 · People, agents, authors

- **In short:** What is asked: store people and agents properly (id + name at the time) in one change (a), or fix your username now and agents later (b)?
  - How Hylla records WHO wrote something: you or an agent.
  - Today a writer is just a text label. The word 'developer' is built in at three places. You never chose it.
  - Your rules: you pick your own username (DL-414). Every write keeps the writer's id AND the name it had then (DL-438 item 5).
  - Left alone: cards keep showing a name you never chose, which DL-414 calls a defect.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *author*: Who wrote a card, comment or answer.
  - *UUID*: an id that never changes.
  - *name history*: the names someone has had, so an old comment shows the name used then.
  - *one push*: DL-438 item 6: projects, levels and board fixes are built together in ONE change.
  - *settings.db*: Hylla's settings file.
  - *T4*: the decision on terminal name vs agent name.
- **Ruled:** a username and UUID; compiled `developer` "is a defect" (DL-414 items 1-2). Every write stores "the agent's UUID AND the name it had at that moment" (DL-438 item 5).
- **Ruled since:** DL-596 item 3 (the board MCP refuses author `developer` on every write).
- **Code:**
  - `pub struct Author(String)` ([lib.rs](crates/hylla-work/src/lib.rs)).
  - Three compiled `"developer"`: `DEVELOPER` in [hylla.rs](app/src-tauri/src/hylla.rs), `DEVELOPER` in [devserver.rs](crates/hylla-fe-api/src/bin/devserver.rs), `DEVELOPER_AUTHOR` in [text.ts](app/src/modules/notices/text.ts).
- **Options:** **a** people and agents as two lists with name histories; each write keeps id + name; one change · **b** people now, agents later (cards converted twice).
  - **b** → changes [I8](#i8), [T4](#t4)
  - *Means (a, Rec):* Two lists in settings.db, people and agents, each with a name history. Every write stores id + name at that moment. 'developer' goes.
  - *Costs (a):* Large. Touches 6 parts of the Rust code (crates) and the desktop card screens.
  - *Opens or blocks (a):* The same agent id replaces today's scattered agent ids. Lets I8 give each orchestrator its own name.
  - *Means (b):* Your username now, agents later. Agents stay text labels for now.
  - *Costs (b):* Every existing card is converted twice: once now, once when agents get ids.
  - *Opens or blocks (b):* Delays I8 and T4 (terminal name vs agent name). Splits the 'one push' DL-438 item 6 asks for.
- **Debaters:** All three reviewers agree: a. Person found the second built-in 'developer'; the first writer found the third.
- **Rec: a.** People and agents are stored properly in one change. The name 'developer', written into the code in three places, goes. Each agent's one id replaces the separate agent ids used today: the one on a workflow agent's card lock, and the one Hylla gives each agent it launches. Hylla's permission package (lagom) and the code-editing sessions record that same id.
  - *Why:* all three designers chose a: one change, cards converted once. Go Tillsyn already kept the name used at the time.
- **Tillsyn:** kept the name used at the time (`ActorID`, `ActorName`).
- **Missing to decide:** how a name history looks on screen is not designed.
- **Card:** `8b5adad3`, `d53ad635`.
- **Unblocks:** Wave 2, the one data step: the people and agents tables; the name 'developer' leaves the code.
- **Shapes:** [I2](#i2), [I8](#i8), [B8](#b8), [B18](#b18), [T7](#t7), [U1](#u1), [B21](#b21)

<a id="i2"></a>
### I2 · What one agent is (board Q24 point 7)

- **In short:** What is asked: two questions: when does an interactive (windowed) agent get its id, and does every headless workflow step stay its own agent?
  - What counts as ONE agent, and when it gets its id. Ruled: one agent = one terminal session (DL-438 item 3).
  - Example: you open a Hylla terminal. You start Claude Code. Later it compacts its memory, or you restart it. Same agent or a new one?
  - Today a workflow step gets an id automatically. A terminal you open in Hylla gets none.
  - Names, recipients, reach and the audit trail all hang off this id.
  - Question 1, an agent in a terminal: when does it get its id? 1a when the terminal opens · 1b when the agent first connects to Hylla (Rec).
  - Question 2, a workflow step: its own agent? 2a yes, every step (Rec; works today) · 2b only if the workflow says so.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *interactive*: an agent in a terminal window you opened.
  - *headless*: an agent with no window, started by a workflow step.
  - *MCP serve / connects to Hylla*: Claude Code starts Hylla's tool server the first time it uses Hylla's tools.
  - *compaction*: Claude Code shrinking its own conversation, then carrying on.
  - *I7*: the decision on locking an agent to its project.
- **Ruled:** "An AGENT is one terminal session" (DL-438 item 3).
- **Code:** today every headless workflow step gets `agent_id: uuid::Uuid::new_v4()` and a card pin (`route.card_id`), automatically ([step.rs](crates/hylla-runtime/src/step.rs)). A Hylla terminal mints nothing.
- **Options:**
  - **1a** A terminal agent gets its id when the terminal opens.
    - *Means:* Every terminal gets an id at once.
    - *Costs:* A plain shell with no agent also counts as an agent.
    - *Opens or blocks:* Ties the id to the terminal's session key, which already survives an app restart.
  - **1b** A terminal agent gets its id when it first connects to Hylla.
    - *Means:* The id is made the first time the agent starts Hylla's tool server (MCP serve). A restart, or Claude Code shrinking its own conversation (compaction), in the same terminal keeps the id; its history notes 'restarted'.
    - *Costs:* The app must know which terminal the connection came from (I7: locking an agent to its project).
    - *Opens or blocks:* Answers Q24 point 7: a restarted or compacted agent is the same agent.
  - **2a** Every workflow step is its own agent, as today.
    - *Means:* Each step gets its own id on the board. This works today.
    - *Costs:* None; it exists.
    - *Opens or blocks:* Every workflow step is its own board identity.
  - **2b** A workflow step is its own agent only when the workflow says so.
    - *Means:* Steps are recorded under the run's orchestrator unless the workflow declares otherwise.
    - *Costs:* Removes a working feature.
    - *Opens or blocks:* Fewer names on the board; fits DL-438 item 3 ('how its inner agents are recorded is the user's to declare').
- **Debaters:** All three reviewers agree: the id comes when the agent first connects to Hylla (first MCP serve); a workflow step is its own agent only if the workflow says so; a restart or conversation shrink (compaction) in the same session keeps the id (UUID), and its history says "restarted". They did not know the workflow runner already gives every step its own id.
- **Rec: 1b + 2a.** A terminal agent gets its id when it first connects to Hylla, and a restart keeps it. Every workflow step stays its own agent, as today.
  - *Why:* the designers chose 1b and 2b, but did not know 2a already works. 2b would remove a working feature, so the Rec keeps 2a. Say if you want 2b.
- **Card:** `fe2f05f2`.
- **On the board:** card 373fff9b item 4f asked this (was card fe2f05f2, now closed). **Answered.**
- **Ruled (DL-535 item 1):** agent ids are UUIDv7. A restarted or compacted agent keeps its id, and each restart is logged as an event on it. Names may repeat.
  - Your concern, kept: "the question is if uuid is too heavy and id system for agents or if it is the right options. … But 10’s of thousands of agents could run through hylla in a month". DL-535 answers it with UUIDv7.
- **Still open:** when a terminal agent's id is minted (1a vs 1b). 2a (each workflow step its own agent) is unchanged.
- **Unblocks:** Wave 2, the one data step: when an agent gets its id, so a restart keeps it.
- **Depends on:** [T1](#t1) — 1a ties the agent id to the terminal's session key, which T1's daemon list holds.
- **Note:** option 1b needs [I7](#i7)'s terminal match. MCP serve already calls `start_live_run` (crates/hylla-mcp/src/lib.rs), so minting the id there would tie it to [U6](#u6)'s live run.
- **Shapes:** [I3](#i3), [I4](#i4), [I8](#i8), [T7](#t7), [U6](#u6), [K9](#k9), [Q2](#q2), [I7](#i7)

<a id="i3"></a>
### I3 · Names

- **In short:** What is asked: what default name does an agent get, and may a new agent reuse a name as soon as the old session ends?
  - Two things. a: what name an agent gets if you set none. b: when a name is free for a new agent.
  - Ruled: no two live agents share a name, in any project (DL-438).
  - Recipients use stable ids. A reused name must not redirect old delivery; a stale selection must fail and refresh the picker (DL-636).
  - a1 (Rec) a pattern {project}-{branch}-{kind}-{n}, e.g. 'hylla-work.ka-orch-1' · a2 the terminal's own name · a3 no default name.
  - b1 (Rec) free as soon as the session ends · b2 free only after a set time.
  - A name like 'orch-ka-1' is one you set by hand (DL-438 item 4). It replaces the default.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *template*: a pattern for default names, e.g. {project}-{branch}-{kind}-{n}.
  - *kind*: NOT defined anywhere. Proposed: 'orch' for an orchestrator, as in DL-438's 'orch-main-1'.
  - *freed*: a new agent may take the name. Old messages still show the old agent (DL-438 item 5).
- **Ruled:** broken if "two live agents hold one name" (DL-438). It has no per-project carve-out, so a name is unique everywhere. "Unique per project" (Tillsyn D4) would break it and is not an option.
  - "Agents carry unique ids; names may repeat" (DL-534 item 7, DL-535 item 1). This matches DL-438 item 5: one name maps to one agent at a time, and a name may be reused later. Your words: "the names can repeat as I described before". Not a clash.
  - Names use a-z 0-9 - _ . only (DL-597 item 2); a branch's "/" becomes "." (DL-620), so work/ka gives work.ka. So a2's `main · claude` is not a valid name.
- **Open:** the default name, and when a name is freed.
- **Debaters:** All three reviewers agree: a name is unique everywhere; inside its own project it is shown shorter.
- **Options:**
  - **a1** Default name from a pattern: project, branch, kind, number, e.g. 'hylla-work.ka-orch-1' ({project}-{branch}-{kind}-{n}; the branch's "/" becomes ".", DL-620).
    - *Means:* An agent you do not name gets e.g. 'hylla-work.ka-orch-1'. Shown shorter inside its own project; that shorter form is not designed.
    - *Costs:* Long to type after @. 'kind' is not defined yet (see Missing).
    - *Opens or blocks:* Unique everywhere, because project and branch are in it. Feeds the Send button (I6).
  - **a2** Default name = the terminal's own name.
    - *Means:* A terminal is named by folder and command, numbered only when two match (DL-462). An agent in the terminal 'main · claude' is called that, until you rename it.
    - *Costs:* Two projects can both have 'main · claude', so the project must be added to stay unique. It has spaces, so it is hard to type after @.
    - *Opens or blocks:* One name for the terminal and the agent (T4's 'one name').
  - **a3** No default name.
    - *Means:* An agent has no @ name until you give it one.
    - *Costs:* You cannot @ an agent you have not named.
    - *Opens or blocks:* Every name is one you chose.
  - **b1** A name is free as soon as the session ends.
    - *Means:* The next agent may take the name at once.
    - *Costs:* An old @ could reach a new agent.
    - *Opens or blocks:* Matches DL-438 item 5 (a name may be reused). History stays true: every write keeps the id.
  - **b2** A name is free only after a set time.
    - *Means:* The name stays reserved for a while after the session ends. You set how long.
    - *Costs:* One more setting to build and enforce.
    - *Opens or blocks:* Fewer wrong deliveries.
- **Rec: a1 + b1.** A default name from the pattern; free as soon as the session ends.
  - *Why:* DL-438 item 5 allows reuse, and every write keeps the id, so history stays true. All three designers agreed: one name, unique everywhere, shorter inside its project. The pattern is the only default that is unique everywhere with no extra step.
- **Missing to decide:** say yes to the default template, and what 'kind' is (or accept 'orch' for orchestrators).
- **Card:** `8b5adad3`.
- **Unblocks:** Wave 2, the one data step: agents' default names, and when a name is free again.
- **Note:** [I8](#i8) keeps 'orchestrator' as a lagom policy name and caller role while retiring it as an author; say whether 'orch' is a kind.
- **Shapes:** [I6](#i6), [T4](#t4), [I4](#i4)

<a id="i4"></a>
### I4 · Recipients (To:)

- **In short:** one combined recipient change, checked in small internal steps; no interim name-based release or routing-only patch (DL-636, DL-637). It ships together with projects and levels; no flat, all-one-level interim release (DL-643). DL-438's own-level-and-below reach holds from day one. Design and isolated probes may continue meanwhile. Recipients are structured data, separate from the Markdown body.
  - The picker, MCP tools and workflows use one shared live-recipient source and the same permission checks. JSON/key-value is the boundary analogy, not a mandate for a literal SQL column.
  - People use the app's picker. Agents use the explicit `to` field. Only those recipients receive the entry.
  - Keep the at-sign parse (DL-639), but give it no delivery authority. A known or unknown name in prose, an email, a quote or code must neither add recipients nor refuse an entry.
  - A section tag or deep link is separate from recipient membership and from an execution prerequisite. A person must already be connected to the relevant card or entry before the tag picker offers them; adding them is an explicit recipient action, never a body-derived side effect.
  - Show **To:** from the stored recipient field, without requiring a duplicate line in the body.
- **Identity:** each recipient has a stable id and a reusable readable name. A rename changes the label, never who received past entries. Audit keeps the actual id, not only the name.
  - Retired names leave the picker. A stale selection fails plainly and offers a refresh; it never redirects silently.
  - A Hylla workflow registers its agents when it launches, within the user's project and level rules. Its declaration determines their lifecycle; temporary run agents leave the picker when the run ends.
- **When an agent ends (DL-637):** a declared, provisional default, not a compiled blanket policy.
  - Local session: confirmed process-owner exit, not merely a released name lock. A dropped connection is not an end. Resume the same id only with same-session proof.
  - Workflow agent: its run ends. A session on another machine ends only when removed under the provisional rule.
  - A missing API end notice does not prove continued work. Plan process visibility with the developer and Valv first; then carry the agreed design into Hylla ([K](#sec-k)).
- **New send to an ended agent:** refuse and keep the text (DL-534 item 7, DL-636, DL-637). Offer forwarding only where the declared rules permit it. A new holder of the same name has a separate id and is never an automatic recipient.
- **An existing unanswered item when its agent ends:** keep it addressed to that agent, show ended, tell the sender at once, and preserve the recipient history (DL-636).
  - Reassignment, starting or restarting an agent must obey the declared user, project, level and Hylla workflow permissions.
  - If the caller cannot recover or reassign, escalate to the declared target: an orchestrator, a higher agent or a person. No fixed 'one level up' rule and no automatic permission grant.
  - Work that depends on the unresolved item stays blocked until the workflow and board declarations' resolution condition is met. Blocks survive restart.
  - Done and archive are possible declared resolutions, never universal release rules. Card grouping alone does not create a wait; [B10](#b10) keeps that choice separate.
- **Delivery:** at once through the MCP channel, never typed into a terminal. Receipts distinguish handed to the connection from acknowledged by the agent (DL-439). Respond / Respond all use actual stored recipients (DL-554, DL-636).
- **Evidence boundary:** the board communication test exercised explicit MCP recipients. Cards `7c063522` and `5055f69e` record the defect and combined replacement. DL-636 and DL-637 are requirements, not proof they shipped; orch's storage recommendation remains subject to implementation checks across app, MCP, phone, workflow and audit paths.
- **Acceptance owed:** parsing stays useful without delivery authority: known and unknown body names cannot send or reject. Rename cannot move old entries; stale picks cannot redirect; forbidden recovery escalates without changing identity; declared dependent work cannot proceed before resolution; restart cannot release the block. Prove the permitted recovery and resolution paths too.
  - Prove the real picker excludes the stale `planner-oai` recipient while preserving historical attribution. Removing past writers from one source is not sufficient evidence.
  - Prove owner exit versus lock release, connection loss without exit, same-session resume, workflow run end and the remote limit. Prove the provisional default can change through declaration without recompiling.
- **Card:** `5055f69e`, `7c063522`, `0c9b28da`.
- **Unblocks:** Wave 3, Rust lane B: explicit recipients with receipts, after the channel test.
- **Depends on:** [L5](#l5) — reach and action authority stay separate; workflow recovery cannot grant access above the caller's declared scope.
- **Depends on:** [B8](#b8) — several recipients per send, each with its own receipt.
- **Depends on:** [I5](#i5) — headless delivery needs the channel test, not an assumed terminal fallback.
- **Depends on:** [I8](#i8) — each agent's channel and author resolve to its actual id.
- **Depends on:** [I3](#i3) — readable names may be reused without transferring historical delivery or pending work.
- **Depends on:** [B1](#b1) — channel delivery must enforce scope across board files.
- **Shapes:** [S3](#s3), [B22](#b22), [B20](#b20)

<a id="i5"></a>
### I5 · Delivery to headless agents

- **In short:** What is asked: do you agree to run a small test first: does a headless agent receive channel messages at all?
  - Can an explicitly addressed item reach an agent with no window (started by a workflow)?
  - Ruled: 'a way to do that is owed' (DL-439 item 3).
  - The snag: Claude Code takes channel messages only when launched with a flag, `--dangerously-load-development-channels` (docs/BOARD_CHANNEL.md). The flag must be confirmed each time Claude starts (docs/BOARD_SETUP.md). A headless agent has nobody to confirm it (DL-439 items 2-3).
  - Whether a headless run gets channel messages at all is not known (card 0c9b28da).
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *headless*: no window; started by a workflow.
  - *spike*: a small trial run, to find out before building.
- **Ruled:** "A way to do that is owed" (DL-439 item 3).
- **Evidence:** whether a headless run gets channel events is "NOT yet known" (card `0c9b28da`).
- **Debaters:** All three reviewers agree: run the small test (spike) first; you rule after if it fails.
- **Options:**
  - **a** Run the small test (spike) first.
    - *Means:* Start one headless Claude Code with the channel and see whether an explicitly addressed item arrives.
    - *Costs:* A small test.
    - *Opens or blocks:* If it works, recipient delivery (I4) covers headless agents too. If it fails, you rule what comes next.
  - **b** Skip the test and design a different route now.
    - *Means:* Design another way to reach headless agents, without testing the channel first.
    - *Costs:* No route is proposed in any source.
    - *Opens or blocks:* Nothing to build from yet.
- **Rec: a.** Run the small test (spike) first: start one headless Claude Code with the channel on and see if an explicitly addressed item arrives. **Needs you** only if it fails.
  - *Why:* All three designers agreed: test it before designing around it.
- **Missing to decide:** no plan exists for a failed test; you would rule then.
- **Card:** `0c9b28da`.
- **Unblocks:** Wave 3, Rust lane B: addressed items that reach agents running without a terminal.
- **Shapes:** [I4](#i4), [O6](#o6)

<a id="i6"></a>
### I6 · Seeing the target before Send

- **In short:** show the selected recipients and their projects before Send. The cross-project picker layout must respect declared reach (DL-636).
  - Sending is instant; there is no undo (DL-439 item 1).
  - Your reason: not to 'send the wrong things to the wrong agents' (card 4233791c).
  - Example: the button reads 'Send to @orch-ka-1 · ● hylla'.
  - If no: a plain Send button. You cannot see who gets it before it goes.
  - Question 2: how should the picker present permitted agents in other projects? 2a switch to that project first · 2b list permitted agents across projects. These are layout proposals, not authority rules.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *picker*: the structured To: control for selecting recipients, separate from the Markdown body.
  - *● hylla*: The project's colour marker and name.
- **Ruled:** delivery is immediate (DL-439 item 1). Your reason: "send the wrong things to the wrong agents" (card `4233791c`).
- **Debaters:** All three reviewers agree: the button reads "Send to @orch-ka-1 · ● hylla"; the picker lists only live agents in the current project.
- **Options:**
  - **a** The Send button names the agent and project; the picker lists only live agents in this project.
    - *Means:* You see who and which project before you send, e.g. 'Send to @orch-ka-1 · ● hylla'. Ended agents do not appear.
    - *Costs:* Small UI work.
    - *Opens or blocks:* Needs I3 names and the project colour marker (S7).
  - **b** A plain Send button.
    - *Means:* The button just says Send.
    - *Costs:* You cannot see who gets it before it goes.
    - *Opens or blocks:* Nothing new to build.
  - **2a** To select an agent in another project, switch to that project first.
    - *Means:* Question 2. The picker stays this project only. You switch the device to the other project (S1), then select its permitted agent in To:.
    - *Costs:* One switch before sending. Nothing new to build.
    - *Opens or blocks:* You always send from inside the agent's own project, so the wrong-project risk stays low.
  - **2b** The picker also lists agents in other projects.
    - *Means:* Question 2. Agents of other projects appear in the picker, each with its project's colour mark; Send names that project, as in a.
    - *Costs:* Not designed or sized in any source.
    - *Opens or blocks:* No switch needed, but an agent of the wrong project is one tap away.
- **Rec: a, adapted for several recipients.** Show every selected recipient and project before Send. List only live recipients allowed by the declared reach rules (DL-636).
  - *Why:* delivery is instant, so the check must happen before Send. A readable name is a label, not routing authority.
- **Missing to decide:** the picker layout across projects. Options 2a and 2b are presentation proposals, not permission rules; neither may bypass or silently narrow the declared reach policy.
- **Card:** `4233791c`.
- **Unblocks:** Wave 3, front end: the Send guard (Send names the agent and the project).
- **Depends on:** [B8](#b8) — several structured recipients use the same identity source and declared reach rules in the app and MCP (DL-636). The Send preview must show all selected recipients. The picker proposals above must respect those rules; typing in the body never bypasses them.
- **Depends on:** [S7](#s7) — option a needs the project colour marker.
- **Depends on:** [S1](#s1) — 2a has you switch the device to the other project.
- **Shapes:** none

<a id="i7"></a>
### I7 · Pinning an agent to its project

- **In short:** What is asked: how is an agent locked to its project and level: the app locks each Hylla terminal and matches outside agents by folder (Rec), board only from Hylla terminals, or the agent names its project on every call?
  - How an agent gets tied to its project and level, before it reads anything.
  - Example: you start Claude Code in lanes/wt-ka. Hylla must lock it to hylla, branch work/ka.
  - Today you make that lock by hand (`hylla policy mint`). Workflow steps get it automatically. A Hylla terminal gets none.
  - This lock is what L3's check reads.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *lock (lagom record) / mint*: a permission record fixing an agent's project and level. The agent cannot change it. 'Mint' = make one.
  - *--mcp-config*: a Claude Code launch option naming which tool servers to use.
  - *channel on*: Claude Code launched to receive live board messages.
  - *exact folder lookup*: Match the agent's folder to exactly one project. No match or two matches is refused.
- **Code:** interactive pins are minted by hand (`hylla policy mint`, [policy.rs](crates/hylla-cli/src/cmd/policy.rs)); workflow steps are pinned by the runtime ([step.rs](crates/hylla-runtime/src/step.rs)); a Hylla terminal mints nothing (no mint call in app/src-tauri or app/src).
- **Options:** **a** the app locks each Hylla terminal; an agent outside Hylla is matched by its exact folder · **b** no board access outside Hylla · **c** the agent names its project on every call, as in Go Tillsyn.
  - **b** → changes [L5](#l5)
  - *Means (a, Rec):* Inside Hylla: the app makes the lock (mints a lagom record) for each terminal it opens. Outside: the agent's folder is matched to exactly one project; zero or two matches is refused.
  - *Costs (a):* Needs a small test (spike) first: does Claude Code's launch option for tool servers (--mcp-config) work while it receives live board messages (channel on)? Not proven how Claude Code takes a per-terminal config without a file in the project folder.
  - *Opens or blocks (a):* Keeps today's way of working (agents started outside Hylla). Feeds L5 points 1 and 5.
  - *Means (b):* Only agents started in a Hylla terminal can use the board.
  - *Costs (b):* Ends today's way of working.
  - *Opens or blocks (b):* L5 point 5's outside-Hylla approval goes away.
  - *Means (c):* Each tool call names the project.
  - *Costs (c):* The agent could name any project.
  - *Opens or blocks (c):* Against the constitution's rule that the boundary is pinned arguments, not what the agent sends.
- **Debaters:** All three reviewers agree (Foundation, Path, Person): the app makes a lock for each Hylla terminal (mint per terminal); outside Hylla, the agent's folder must match exactly one project.
- **Rec: a.** The app locks each Hylla terminal; an outside agent is matched by exact folder. First a small test (spike) must prove that Claude Code's tool-server launch option (--mcp-config) works while it receives live board messages (channel on); not proven.
  - *Why:* All three designers chose a lock per Hylla terminal plus an exact folder match outside: agents outside Hylla keep working while each is tied to exactly one project.
- **Tillsyn:** every call named its project (project_id) (Tillsyn D9).
- **Missing to decide:** no plan if the launch-option test (--mcp-config) fails.
- **Card:** `8b5adad3`.
- **Unblocks:** Wave 3, Rust lane A: each terminal locked to its project, after the `--mcp-config` test.
- **Depends on:** [T5](#t5) — I7 a locks each Hylla terminal to its project, which is T5's answer (folder, then the active project); outside agents need an exact match. Say whether Hylla terminals keep T5's fallback.
- **Depends on:** [P3](#p3) — nested sub-projects (P3 c) make one folder match two project roots, which I7 a refuses.
- **Depends on:** [K8](#k8) — I7 a mints a lock when a terminal opens; under K8 d valv starts that terminal, so both act at one spawn point.
- **Depends on:** [I2](#i2) — the lock holds the agent's id; I2's open point (id minted at terminal open, 1a, or at first MCP connect, 1b) decides when the lock can be minted.
- **Depends on:** DL-534 item 7 (L5 point 1, ruled) — you or the orchestrator above sets an agent's level, so the lock needs an assign path, not only the folder.
- **Depends on:** DL-438 item 2 — one orchestrator per branch: a lane worktree (lanes/wt-ka) is another folder of the same project; say how it matches.
- **Shapes:** [L3](#l3), [L5](#l5)

<a id="i8"></a>
### I8 · Retire the author word `orchestrator`

- **In short:** What is asked: stop asking every question under the one shared author 'orchestrator', so each orchestrator asks under its own id and name?
  - Today all orchestrators ask as 'orchestrator' (DL-413 item 3). The live channel listens for that one author.
  - But a project may now run several named orchestrators (DL-438), and a built-in author word is a defect (DL-414).
  - Example: orch-main-1 and orch-ka-1 both ask a question. Your answer to one reaches both, or the wrong one.
  - Left alone: answers cannot go to one specific orchestrator.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *author word*: The text stored as who asked, here 'orchestrator'.
  - *lagom policy name*: The name of a shipped permission set. 'orchestrator' is one; it is not an author.
  - *caller role*: BoardCaller::Orchestrator in the code: the kind of caller with no card pin. Also not an author.
- **Q:** Questions are asked as one shared author, `orchestrator`. A project may now run several named orchestrators. Retire the shared word?
- **Ruled, and they clash (clash C5):** "Orchestrator questions are asked as author `orchestrator`" (DL-413 item 3) · "A project may have several orchestrators", each with its own name (DL-438 items 2 and 4) · a compiled author word (`developer`) "is a defect" (DL-414 item 1).
- **Code:**
  - The channel watches one author, taken from the `--board-channel` flag (`board_channel` in [serve.rs](crates/hylla-cli/src/cmd/serve.rs); `BoardChannel::new` in [board_channel.rs](crates/hylla-mcp/src/board_channel.rs)).
  - As an author, `"orchestrator"` appears only in tests (keyword search, not proven).
  - The same string also ships as a seeded lagom policy name (`seed/lagom_policies.json` in hylla-settings) and as a compiled caller role, `BoardCaller::Orchestrator` ([card.rs](crates/hylla-mcp/src/tools/card.rs)). A keyword retire would hit both.
- **Options:** **a** retire it: each orchestrator asks and is answered under its own id and name (Author {uuid, name}) ([I1](#i1), [I2](#i2)) · **b** keep one shared author beside named agents.
  - *Means (a, Rec):* Questions and answers carry the asker's own id and name (from I1, I2).
  - *Costs (a):* A new ruling replacing DL-413 item 3. Built in the same change as I1.
  - *Opens or blocks (a):* Answers reach the right orchestrator. The policy name and the caller role stay unless you say.
  - *Means (b):* Questions stay under 'orchestrator'.
  - *Costs (b):* Clashes with DL-438 and DL-414.
  - *Opens or blocks (b):* Several orchestrators keep getting each other's answers.
- **Debaters:** none; raised by the Tillsyn comparison (Tillsyn D4 item 4, [C] §3 item 11).
- **Rec: a**, built in the same change as [I1](#i1): each orchestrator asks and is answered under its own id and name, so your answer reaches only the one that asked. The permission set named 'orchestrator' (lagom policy name) and the code's caller kind (caller role) are separate and stay unless you say. **Needs you:** a new ruling (DL) that replaces DL-413 item 3.
  - *Why:* Rec a, with I1: several orchestrators need their own names, and a built-in author word is already ruled a defect. Raised by the Tillsyn comparison, not argued by the designers.
- **Missing to decide:** Whether the permission set named 'orchestrator' (lagom policy name) and the code's caller kind (BoardCaller::Orchestrator) should also be renamed is not asked anywhere.
- **Card:** `d53ad635`.
- **Unblocks:** Wave 2, the one data step: the shared author 'orchestrator' goes; each orchestrator asks under its own id.
- **Shapes:** [I4](#i4), [B22](#b22)

---

<a id="sec-b"></a>
## B · The board

- **In short:** What is asked: context: what the board section covers and where to start reading.
  - This section is about the board: the cards, how they link to each other and to code, and the board screen.
  - Read B1 first. It decides whether each project gets its own board file, and B3, B10 and B16 change with it.
  - Then read B3 and B4. These are the two link kinds: BLOCKED BY (a wait) and DEPENDS ON (needs a real thing). B5 and Naming pick the new name for DEPENDS ON. B6 follows B4.
  - B7-B11 are card kinds, send, drafts, card rules and the screen. B12-B15 are the graph view, the decision chain, embeddings and search. B16 is moving a card to another project; B17 removes old code.
  - B18 is your new idea: a card linked to a GitHub issue, kept in sync both ways. Debated once, with a Rec; discussion only, nothing ruled.
  - B19 is markup from a card (DL-585). B20-B22 are to plan together: watches and notification types, communication vs execution cards (DL-584), a Waiting-for-agent column.
  - B23 is your nesting idea (TALK card f2edb062): sub-cards, replies on replies, and how strict. Asked on card 2042d042.
  - Needs you: B1, B4, B6, B9, B10, B12 (its two exceptions), B13, B14, B23 and Naming.
  - Agreed by all three designers (the three planning agents that argued each decision): B8, B11, B15 and B17. Read them, then accept or object.
  - The rest have a recommendation: B2, B3, B5, B7 and B16. Some still hold a small open question.
- **Words used:**
  - *card*: one note on the board, such as a task, a question or a decision.
  - *board file*: the file on disk that holds the cards. Today that is one file, work.db.
  - *BLOCKED BY*: a wait, 'cannot happen until X is done'. Card to card only.
  - *DEPENDS ON*: the card relies on a real thing outside the board, e.g. a function or papers.
  - *embedding*: numbers for a text's meaning, so you can search by meaning.
  - *card kind*: a type of card, e.g. task, decision, question.

<a id="b1"></a>
### B1 · One board file per project

- **In short:** What is asked: should each project's cards live in their own board file, or stay in one shared file?
  - Today every project's cards sit in one file, work.db.
  - Example: the 'hylla' project's cards in one file, the 'thesis' project's cards in another.
  - You already said: "so yes, separate files and naving to project changes the whole app display" (card 4233791c).
  - An older default says one work.db (DL-348 item 18). Choosing a means you write a new ruling that replaces it.
  - Why it matters: it decides how cards in two projects can link, and how a card moves between projects.
  - If left alone: one shared file stays. Splitting later means changing your stored cards a second time.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *project id*: a unique code Hylla gives each project.
  - *job size*: Large / Medium / Small amount of build work.
  - *card / board item*: One note on the board: a task, a question, a decision.
  - *work.db*: The single file that holds every board's cards today.
  - *data step*: A one-time change to your stored data when the file layout changes, backed up and checked first (DL-445 item 4).
  - *artifact*: A named, separately addressed section of Hylla's data (a repo, a board). Every card's address starts with one.
  - *the bell*: The list of things waiting for you, across all projects.
  - *isolation*: One project's cards cannot show up in another project's view by mistake.
- **Ruled:** "[DEFAULT] The work graph lives in its own `work.db`" (DL-348 item 18). The system agent "has its own board and its own database" (DL-450 item 4). Your words: "so yes, separate files and naving to project changes the whole app display" (card `4233791c`).
- **Code:** one file, `DataDirs::work_db` ([data_dir.rs](crates/hylla-config/src/data_dir.rs)); 11 non-test files open it ([PL] §2.B).
- **Options:** **a** one board file for each project (projects/<project id>/work.db). Large job. The bell and search across all projects must open every file · **b** one shared board file, with a section for each project. Medium job · **c** each card names its project in one shared board file; views filter on it. Small job.
  - **b** → changes [B3](#b3), [B10](#b10), [B16](#b16)
  - **c** → changes [B3](#b3), [B10](#b10), [B16](#b16)
  - *Means (a, Rec):* Each project gets projects/<project id>/work.db. Its board is its own artifact, board:<project id>. Archive or delete a project = move or remove one file. A project's view cannot leak another's cards: they are not in the file.
  - *Costs (a):* Large job: about 11 places in the code open work.db today. The bell and search across all projects must open every file; how slow that is has not been measured.
  - *Opens or blocks (a):* Opens true per-project separation. Makes three other decisions harder: a wait on another project's card must go through a stand-in node (B3, BLOCKED BY rules); the delete guard only sees its own file (B10, card rules); moving a card to another project needs a crash-safe two-step (B16). Needs a new ruling replacing DL-348 item 18.
  - *Means (b):* Still one work.db, but each project's cards live under their own artifact id. One query can serve the bell and wide search.
  - *Costs (b):* Medium job. Separation depends on code always passing the right section. Deleting a project means removing rows, not a file.
  - *Opens or blocks (b):* Keeps cross-project waits, the delete guard and moving cards inside one file, so B3, B10 and B16 stay simple. Goes against your words on card 4233791c.
  - *Means (c):* Everything as today; each card carries a project field and views filter on it.
  - *Costs (c):* Smallest job. A forgotten filter shows one project's cards in another's view. Tillsyn's shared file had exactly this: no read isolation between projects.
  - *Opens or blocks (c):* Same simple B3, B10, B16 as b. Weakest separation; also against your words.
- **Debaters:** Foundation and Person: a. Path chose b, switched to a on your words: a later split is a second data step.
- **Rec: a**, one board file for each project, done in the one data step (the single change to your stored cards). If [F2](#f2) takes its Rec, a link's address never names a file, so links survive the split.
  - *Why:* a. It matches what you said. It lands in the same one data step, so your cards are changed only once. If F2 takes its Rec (b), a link's address never names a file, so links survive the split. Foundation and Person chose a; Path chose b, then switched to a because a later split would be a second data step. The Tillsyn comparison found the shared file had no isolation and recommends one file per project.
- **Needs you:** a new DL naming DL-348 item 18 superseded.
- **Would change it:** reverse lookup over many files measured too slow (not proven).
- **Tillsyn:** one shared file, no read isolation (Tillsyn D1).
- **Your answer so far:** No choice recorded in YOUR ANSWERS yet. Your earlier card words (4233791c) match the Rec a.
- **Missing to decide:** Not measured: whether opening one file per project makes the bell and search too slow.
- **Card:** `8b5adad3`, `d53ad635`.
- **Unblocks:** Wave 2, the one data step: one board file per project, then the one hand-run change to your cards.
- **Depends on:** DL-614 item 1 — bell notices are kept in work.db beside the board; with one file per project, say which file holds them (and B18's outbox).
- **Shapes:** [L4](#l4), [B2](#b2), [B3](#b3), [B10](#b10), [B16](#b16), [S3](#s3), [L3](#l3), [B15](#b15), [A1](#a1), [I4](#i4)

<a id="b2"></a>
### B2 · The board's branch

- **In short:** What is asked: does a work branch get its own board area, or do all cards stay on main's board with a branch field?
  - Rec: b, one board on main, each card naming its branch. Moving a card between branches changes only a field, so its address and every link to it stay. Today the word 'main' is written into the code; it moves into F2's list of which file holds what.
  - Each piece of work runs on its own git branch, for example work/ka.
  - The question: does that branch get its own separate board area, or do all cards stay on main's board, each card saying which branch it is for?
  - Today every card's address starts hylla.work@main, whatever branch its work is on. The branch is a separate link from the card to a branch node.
  - Why it matters: a card's address is how links find it. If moving a card to another branch changes its address, links to it break.
  - If left alone: today's model (b) stays, with the branch name compiled into the code.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *branch*: In git: a copy of the work that has split off and will be merged back. A 'lane' is one branch where one piece of work happens.
  - *path id*: A card's address inside the board, e.g. hylla.work@main/card/<key>. Links point at it.
  - *handle*: The one piece of code every board read goes through.
  - *collapse tool*: A tool that merges a branch back into main in an artifact's graph. DL-419 item 2 promises it; it is not built.
- **Q:** Does a work branch get its own board area, or do all cards stay on main's board, each card naming its branch?
- **Ruled:** scoped "by database, artifact, version, snapshot, git hash" (DL-423 item 6). "a merge keeps the history" (DL-419 item 3).
- **Code:** every card id is rooted at the compiled `hylla.work@main` (`WORK_BRANCH = "main"`, defined in both [lib.rs](crates/hylla-work/src/lib.rs) and [work_board.rs](crates/hylla-fe-api/src/work_board.rs)), whatever branch the card's work is on. A card's own branch is an `OnBranch` edge to a `work.branch` node (`WorkNode.branch`).
- **Options:**
  - **a** Each git branch gets its own board area.
    - *Means:* Each branch gets its own board area. Cards for work/ka live in a separate work/ka area. A card planned on main and then handed to a lane moves there and gets a new address.
    - *Costs:* Links to a moved card (waits, comments, mentions) break unless rewritten. Merging back needs a tool that is not built (DL-419 item 2).
    - *Opens or blocks:* A board that mirrors git exactly. The board view (B11) shows separate boards instead of branch buttons.
  - **b** One board on main; each card names its branch, and every board read filters by branch.
    - *Means:* One board on main; each card names its branch. A card keeps one address for life, and its branch is a field. Every board read filters by branch automatically.
    - *Costs:* Small. Separation relies on that one built-in filter.
    - *Opens or blocks:* B11's branch buttons (All · main · work/ka). Moving a card between branches never breaks a link.
- **Debaters:** Foundation: a. Path and Person: b.
- **Rec: b.** One board on main; each card names its branch. Moving a card to another branch changes only that field, so its address and every link to it stay. The words 'main' and 'hylla.work', written into the code today, move into F2's list of which file holds what ([F2](#f2)).
  - *Why:* b. Moving a card between branches only changes a field, so its address and every link to it stay. Path and Person chose b; Foundation chose a.
- **Would change it:** cards rarely move between branches (not measured).
- **Missing to decide:** Not measured: how often cards really move between branches. If rarely, a becomes more attractive.
- **Card:** none (new).
- **Unblocks:** Wave 2, the one data step: a branch field on each card of main's board.
- **Depends on:** [L5](#l5) — ruled L5 point 3 ('sibling branches' boards are hidden', DL-534 item 7) means, under b, the branch filter on one board.
- **Shapes:** [B11](#b11), [B10](#b10)

<a id="b3"></a>
### B3 · BLOCKED BY

- **In short:** What is asked: four small rules for BLOCKED BY (a wait).
  - BLOCKED BY means "this cannot happen until X is done". It is a wait, not reliance (DL-469 item 1).
  - Already ruled: a blocked card cannot move forward, and Hylla names the blocker (DL-424 item 2). A wait may cross boards and branches.
  - Today none of it is built: there is no blocked-by link in the code, and moving a card checks only its kind and column.
  - a: refuse loops? (a1 yes, a2 no)
  - b: how is a wait on another project's card stored? (b1 anchor, b2 direct link). Matters only if B1 = one file per project.
  - c: a capacity wait waits on "a named group of items". What is the group? (c1 a parent card, c2 a label, c3 no group)
  - d: who may shift (remove or re-point) a wait? (d1 only you, d2 you or a declared workflow step, d3 anyone who can see the card)
  - Example: 'phone Paste works' waits on 'land the paste fix', which sits on another project's board.
  - Rec: a1, b1, c1, d2.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *loop (cycle)*: A waits on B and B waits on A. Neither can ever move.
  - *anchor*: a small stand-in in the card's own file. It holds the address of a thing in another file.
  - *F1*: the decision on how a link crosses from one file to another.
  - *capacity wait*: wait until a named group of cards finishes, so the machine is free enough.
  - *shift a wait*: remove it, or point it at something else, so the card may move sooner (DL-469: "most waits could be shifted, by a person or by code").
  - *parent card*: a card other cards belong to. Built today as the `ChildOf` link (card to card).
  - *declared workflow step*: a step in a workflow you wrote. Hylla runs only what is declared.
  - *reach*: What you or an agent is allowed to see. A card outside it shows only as 'an item outside your reach'.
- **Ruled (not asked):** "BLOCKED BY links a board item ONLY to other board items" (DL-467 item 1). "BLOCKED BY means 'this cannot happen until X is done'. It is a wait, not a dependency: it is not the up/down axis, and its ends need not be siblings, parent and child, or on the same board" (DL-469 item 1). It may cross boards and lanes, and may wait on capacity: "until a named group of items finishes, so the machine is free enough". "Most waits could be shifted, by a person or by code" (DL-469 item 1). In a graph view it has its own style and "never decides a node's level or column" (DL-469 item 2). "A blocked card cannot move forward at all … Hylla refuses the move and names the blocker" (DL-424 item 2).
- **Code:** no `BlockedBy` in `WorkEdgeKind`; `move_card` checks kind, board card and declared column only ([lib.rs](crates/hylla-work/src/lib.rs)). `WorkEdgeKind::admits` checks only local node kinds.
- **Open:** a refuse a cycle? · b how a wait on another board is stored · c how a capacity wait names its group · d who may shift a wait. (Crossing boards is ruled, DL-469.)
- **Options:** a1 refuse loops / a2 allow loops · b1 a wait on another project's card goes through an anchor (a small stand-in in this card's file) / b2 a wait on another project's card is a direct link · c1 the group is a parent card / c2 the group is a label / c3 no group: one wait per card · d1 only you shift a wait / d2 you, or a workflow step you declared / d3 anyone who can see the card.
  - *Means (a1, Rec):* When you add 'A waits on B', Hylla follows B's waits, across boards. If it gets back to A, the link is refused. If a board on the path cannot be read, the link is refused and that board is named.
  - *Costs (a1):* A walk on every new wait, opening other boards' files.
  - *Opens or blocks (a1):* No card can get stuck in a loop. Same as Azure DevOps, which refuses circular predecessor links.
  - *Means (a2):* A loop can be made. Both cards are then stuck; each refused move names the other.
  - *Costs (a2):* Nothing to build; you find and break loops by hand.
  - *Opens or blocks (a2):* No designer proposed it.
  - *Means (b1, Rec):* The card's own file holds a stand-in with the far card's address; the wait points at it. At move time Hylla opens the far board to see if the blocker is done. Unreadable: the move is refused, 'can't check blocker in ● bage'.
  - *Costs (b1):* The check happens at move time only. Two files cannot be saved in one step, so it is not a lasting guarantee; the board says so.
  - *Opens or blocks (b1):* Needs F1 (how a link crosses files) to choose the anchor. Only matters if B1 gives each project its own file.
  - *Means (b2):* The link names a card in another file directly (F1 option a).
  - *Costs (b2):* Today's readers silently skip a link whose far end is not in their file, so the wait would vanish until every reader is fixed.
  - *Opens or blocks (b2):* Needs F1's option a and a sweep of every reader.
  - *Means (c1, Rec):* A capacity group is a card. Cards join it as its children (the `ChildOf` link, built today). 'Wait until the night batch finishes' = BLOCKED BY the 'night batch' card. The wait clears when that card and all its children are done.
  - *Costs (c1):* The move check must walk the group card's children, not one card. You make one card per group.
  - *Opens or blocks (c1):* Stays inside DL-467 item 1: BLOCKED BY points at a board item. A card added to the group later is covered.
  - *Means (c2):* A group is a name you put on cards, like a tag. The wait names the tag and clears when no open card carries it.
  - *Costs (c2):* A tag is not a board item, so this needs a new ruling changing DL-467 item 1. Tags are a new thing to build.
  - *Opens or blocks (c2):* Groups need no extra card.
  - *Means (c3):* No group: the card waits on each card by its own BLOCKED BY link.
  - *Costs (c3):* Nothing new to build. A card added to the batch later is not waited on unless you add a link.
  - *Opens or blocks (c3):* 'Wait for capacity' has no name on the board.
  - *Means (d1):* Only you can remove or re-point a wait. An agent that wants one shifted asks you on the board.
  - *Costs (d1):* Every shift waits for you.
  - *Opens or blocks (d1):* Blocks code shifting a wait, which DL-469 says can happen ("by a person or by code").
  - *Means (d2, Rec):* You can shift any wait. Code can shift one only through a workflow step you declared. Each shift is recorded on the card: who, when, why.
  - *Costs (d2):* Workflows need a declared 'may shift waits' step, and the move check must record each shift.
  - *Opens or blocks (d2):* Matches DL-469's "by a person or by code". Hylla still hardcodes nothing: code acts only by your declaration.
  - *Means (d3):* Any person or agent that can see the card can shift its wait.
  - *Costs (d3):* An agent could clear its own blocker to get moving.
  - *Opens or blocks (d3):* The wait stops meaning much.
- **Debaters:** All three: cycle refusal, cross-project allowed. The designs predate DL-467 and DL-469; they confirm board-only, and that a wait may cross boards. They did not debate c or d (written in this file for DL-471).
- **Best practice agrees:** Azure DevOps Predecessor/Successor is acyclic ("An error appears when you attempt to create circular relationships") and "You can create predecessor-successor links across projects" ([Azure link types](https://learn.microsoft.com/en-us/azure/devops/boards/queries/link-type-reference)).
- **Rec:** a1 refuse loops · b1 a wait on another project's card goes through an anchor (a small stand-in in this card's file) · c1 a capacity group is a parent card · d2 you, or a workflow step you declared, may shift a wait.
  - *Why:* a1 and b1: all three designers agree, and Azure DevOps refuses circular links and allows links across projects. c1 keeps BLOCKED BY between board items (DL-467 item 1) with a link built today. d2 is DL-469's own words, "by a person or by code", with code acting only by declaration.
  1. Creating a link runs the cycle check across every board on the path. If a board on it cannot be read, the link is refused and that board named (fail loud). Never created unchecked.
  2. Across projects ([B1](#b1): separate files), the edge goes to an anchor. Rule: BLOCKED BY → a board item, or an anchor whose address is a board item. DEPENDS ON → an anchor whose address is never a board. Anything else is refused, with tests both ways.
  3. At move time, an unreadable far board refuses the move: "can't check blocker in ● bage". A blocker outside your reach shows as "an item outside your reach".
  4. The gate is a check at move time, not a lasting guarantee across files, because two files cannot be saved in one step (your deferred-work list records this as RM10 (c)); the board says so.
  5. Every rule gets a test seen failing first.
- **Tillsyn:** `DependsOn` and `BlockedBy` were both lists of card ids in card JSON, not real links ([R] §1.5).
- **Missing to decide:** Nothing. c and d are new: no designer argued them, so check that c1 and d2 match what you meant in DL-469.
- **Card:** `d0926-owed-work-graph-view-with-blocker-navigation`.
- **Unblocks:** Wave 2, the one data step: the blocked-by rules. Wave 3 then shows blockers and names a refused move.
- **Depends on:** [F5](#f5) — a1 walks waits across boards in Wave 2; that is the walker's cross-file hop, which F5 puts in Wave 3 with B12.
- **Depends on:** [L3](#l3) — a1 refuses when a board on the path cannot be read, and rule 3 shows 'an item outside your reach'; both need the reach check L3 builds in Wave 3.
- **Note:** under [B10](#b10) 1a, walking a group card's children (c1) is redundant; under 1b it is required. A moved blocker leaves a moved-to link ([B16](#b16), [F3](#f3)) the move-time check must follow.
- **Depends on:** [B23](#b23) — c1 holds a capacity group through `child_of`; B23's One-type would replace that link, so c1 would need restating.
- **Shapes:** [B10](#b10), [B13](#b13)

<a id="b4"></a>
### B4 · DEPENDS ON: what it may point at, and how it is stored

- **In short:** What is asked: move board links to their own stored label so 'depends_on' means only DEPENDS ON (big job), or leave them? And may DEPENDS ON point at code functions from Wave 2?
  - Ruled: DEPENDS ON points only at real things outside the board: code, a file, papers, a database (DL-467 item 2). It never overlaps BLOCKED BY (item 3).
  - The problem: on disk, every board link today (child of, refers to, blocked by…) is filed under the broad label 'depends_on'. So 'card A is a child of card B' looks like 'A depends on a card', which DL-467 calls broken.
  - Q1: how to fix that filing: a leave it, add a finer word · b (Rec) give board links their own label.
  - Q2: may DEPENDS ON point at code functions from Wave 2? 2-yes (Rec), once the F7 test passes · 2-no, files only until D3.
  - Example: card 'fix paste' depends on the function paste_handler in the code store.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *DEPENDS ON*: The link from a card to a real thing it relies on. Its name may change (B5, Naming).
  - *broad label (family)*: the top-level label every stored link has. Hylla has three: depends_on, contains, defines_value_of. Only depends_on may carry a finer word like 'calls'.
  - *refs*: Today a card lists code addresses inside its own stored text, not as links. DL-466 calls 'written as text, not as an edge' broken.
  - *Wave 2*: the build stage where your stored cards are changed once.
  - *F7 test*: checks that a function keeps its id when code is re-read.
  - *D3*: the planned fix to which function owns a doc comment; it may change ids.
- **Ruled (not asked):** "DEPENDS ON never links to a board item. It links to real, existing things: for code, a node in a graph (ideally a function or block, also one from a library), a file, or a resource: an ingested database, a set of papers to review, research" (DL-467 item 2). Broken if "a depends-on edge points at a board item" (DL-467). How the link is stored (local anchor or direct edge) is [F1](#f1), still open.
- **Why (Tillsyn):** `DependsOn` and `BlockedBy` were both lists of card ids, two links meaning one thing; its own plan dropped depends_on as "Redundant with parent-child + `blocked_by`" ([R] §1.5). DL-467 prevents that.
- **Code:**
  - Every work edge is stored under `EdgeFamily::DependsOn`, with the kind as `relation_kind` (`WorkGraph::edge`, [lib.rs](crates/hylla-work/src/lib.rs)). So in storage "depends on" already means "any work edge".
  - Only `EdgeFamily::DependsOn` may carry a `relation_kind` (`validate_relation_kind`, [edge.rs](crates/hylla-model/src/edge.rs)).
  - A card already points at real things: `WorkNode.refs: Vec<CorpusRef>`, held in the content, not as an edge. That is DL-466's broken-if: "a dependency can only be written as text, not as an edge". On MCP it is `refs` ("Corpus nodes it concerns"); `work_refs` are `refers_to` edges to board items ([card.rs](crates/hylla-mcp/src/tools/card.rs)).
  - `CorpusRef::validate` already refuses a board target ("a work node is a work ref, not a corpus ref"), by comparing with the literal `WORK_ARTIFACT_ID = "hylla.work"`.
- **The designs** all let DEPENDS ON point at a card (DL-466 item 3). DL-467 replaces that.
- **Options (storage):**
  - **a** Leave the filing as it is; add a finer word for the new link.
    - *Means:* Question 1. Nothing moves on disk. Blocked by, child of and refers to stay filed under 'depends_on', pointing at cards: the overlap DL-467 item 3 forbids, at the storage level.
    - *Costs:* A medium job. A check on the broad label would flag every board link, so checks must use the finer word instead.
    - *Opens or blocks:* Needs your ruling that the broad label does not count as 'the link' under DL-467.
  - **b** Give every board-internal link its own broad label.
    - *Means:* Question 1. Blocked by, child of, refers to, on branch, answers, plans, made, moved-to and the rest get a new broad label. On a board, 'depends_on' then means only DEPENDS ON.
    - *Costs:* A large job: a change to the data model and storage, done in the one data step. Today only the 'depends_on' label may carry a finer word, so that rule changes too.
    - *Opens or blocks:* One label, one meaning. It also brings three things: a link to a thing that does not exist is refused; a link to any board is refused; today's code addresses written inside cards become real links.
  - **2-yes** DEPENDS ON may point at code functions from Wave 2, once the F7 test passes.
    - *Means:* Question 2. A card can link straight to a function.
    - *Costs:* Rests on F7 passing; if it fails, files only until D3.
    - *Opens or blocks:* One-step card-to-code (B12) early.
  - **2-no** Files and resources only until D3.
    - *Means:* Question 2. Files and papers only until D3; functions come later.
    - *Costs:* Narrows DL-467 item 2 for a while, which only you can do (DL-348 item 11).
    - *Opens or blocks:* Delays the code side of B12.
- **Debaters:** Foundation and Path: a. Person: b. The correction pass's rulings and graph checks: b.
- **Rec: b + 2-yes.** (The Rec itself changed from a to b in the correction pass.) Board links get their own stored label, so on a board 'depends_on' means only DEPENDS ON. DEPENDS ON may point at code functions from Wave 2, once the F7 test passes. Plus the five rules below.
  - *Why:* Q1 b is the only option where the stored label means one thing, as DL-467 demands. Foundation and Path picked a before DL-467 existed; Person picked b. Q2 yes, because DL-466 item 5's 'files first' covers only plans and made links.
  1. A target that does not exist is refused when the link is written (DL-467 item 2: "real, existing"). A planned file is a plans link ([B6](#b6)), never this one.
  2. A target on any board is refused, by checking what kind of store it is in (F2's list), never by matching one board's name. Tests seen failing for another project's board and the system board.
  3. The code addresses cards hold in their text today become this link in the one data step; card-to-card 'refers to' links stay inside the board. The agents' tool fields are renamed with [B5](#b5), so they say the chosen word, not "concerns".
  4. A library function is linkable once that library is ingested; until then, its file or the library resource.
     - Its stored address is machine-free: package, version and path inside the package, e.g. `crate:itoa@1.0.18/src/lib.rs` (DL-538), the id it would get if ingested (DL-484).
  5. The stored finer word uses the new name ([Naming](#naming)). The code store's own 'depends_on' label is a different thing and is not renamed.
- **Needs you:** may DEPENDS ON link to code nodes from Wave 2, once the [F7](#f7) probe passes? Rec: yes. DL-466 item 5's "files first" covers plans and made only. If the probe fails, files and resources only until [D3](#d3) lands; that narrows DL-467 item 2 for a time (DL-348 item 11).
- **Would change it:** you rule that the storage family is not "the edge"; then a, plus a test that refuses any DependsOn-family edge whose target is a board item.
- **Not proven:** whether any reader walks work edges by family. Corpus readers that match by family exist (communities.rs, community_projection.rs, hylla-concept resolve.rs and sense.rs); none reads work.db.
- **Missing to decide:** not proven: whether any reader walks board links by the broad label. Code readers do; none found reads work.db.
- **Card:** `251f7ce2`.
- **Unblocks:** Wave 2, the one data step: board links in their own family; links to functions if the F7 test passes.
- **RULED (orch, DL-337 item 10):** [T7](#t7) 1a retires step_of in Wave 7, in a second data step of its own. Wave 2's data step does not wait for T7, [U1](#u1) or [U6](#u6). DL-445 item 4 allows one data step per schema change, so two steps are within the rule.
- **Depends on:** [F3](#f3) — rule 1 refuses a target that does not exist; F3 has a 'not ingested' state and F2 c (chosen 2026-10-30) links not-ingested papers by address or path. Say whether those count as existing.
- **Note:** [B6](#b6) b would make this storage accept targets that do not exist yet; answer B4 and B6 together.
- **Shapes:** [B5](#b5), [B6](#b6), [B12](#b12), [B13](#b13), [Q4](#q4), [P5](#p5)

<a id="b5"></a>
### B5 · DEPENDS ON's name

- **In short:** What is asked: rename DEPENDS ON, and should the stored database word change too? (The word itself is chosen in Naming.)
  - Rec: a, rename, and store the new word too. Pick the word itself in Naming (Rec: 'relies on').
  - You asked for a clearer name for DEPENDS ON, and many ideas (DL-467 item 2: the name is yours).
  - It means: the card really relies on a real thing that exists.
  - BLOCKED BY means a wait. This name must never read like a wait.
  - 'depends on' already means other things in Hylla's code, and trackers like YouTrack use it for order.
  - Two questions here: rename it? and should the stored word in the database change too?
  - Which word: see Naming. Top three: relies on, uses, draws on.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *label*: The word you see on screen and in docs.
  - *stored verb*: The word written in the database for this link (its sub-label). Agents and search see it.
  - *MCP*: The tool interface agents use to read and write the board. Tool names follow the word.
- **Q:** Rename DEPENDS ON, and change the word stored in the database too? You asked: "maybe we change the wording for depends on so it is more clear? what do we change it to? put many suggestions in that file!" (2026-10-02, corrections-after-launch.md). DL-467 item 2: "naming options are owed to the developer".
- **Options:**
  - **a** Rename, and store the new word too.
    - *Means:* The screen, docs, agent tools and database all say the new word (e.g. 'relies on' / relies_on).
    - *Costs:* Agent tool fields are renamed in the one data step (B4). The code store's own 'depends_on' label stays; it is a different thing.
    - *Opens or blocks:* 'depends on' stops meaning four things on the board. Clean only if B4's storage question takes b.
  - **b** Rename the label only.
    - *Means:* You see the new word; the database keeps 'depends_on'.
    - *Costs:* Screen and data disagree; agents reading raw data see the old word.
    - *Opens or blocks:* No designer proposed it.
  - **c** Keep 'depends on'.
    - *Means:* No rename.
    - *Costs:* The word already means code links, lock-file links and every board link, and trackers read it as order (a wait).
    - *Opens or blocks:* Not recommended; you asked for a clearer word.
- **Which word:** 21 names, ranked, each with its reason: see [Naming the depends-on edge](#naming). Its result was re-ranked after DL-469 made BLOCKED BY a wait.
- **Rec: a.** Rename, and store the new word too, so the label you see and the stored word match ([B4](#b4) item 5). The word itself is chosen in Naming, where the Rec is 'relies on'.
  - *Why:* a: the screen and the data then say the same thing. b leaves agents reading the old word; c keeps a word that already means four things.
- **Card:** none (DL-467 item 2).
- **Unblocks:** Wave 2, the one data step: the stored word for DEPENDS ON. The word itself is chosen in Naming.
- **Shapes:** [Naming](#naming)

<a id="b6"></a>
### B6 · Plans and made links

- **In short:** Q1 remains open: are 'plans' and 'made' separate links from DEPENDS ON, or one link with a role field? Q2 is ruled: picker links are structured data with graph edges, never parsed from body text (DL-644/650/655).
  - Planning cards point at files they will create or change; done cards point at what was made (DL-466 item 5).
  - Q1: are 'plans' and 'made' their own links, apart from DEPENDS ON (a, Rec), or one link with a role field (b)?
  - The difference: a plans target may not exist yet; a DEPENDS ON target must exist; a made link is fixed to one version.
  - Your test: if plans and DEPENDS ON feel like two links doing one thing, pick b.
  - Q2 ruled: `[[` opens the picker. Picking writes a Markdown display link and structured `links`; a `refers_to` edge records the reference. Body text is never parsed back into links or recipients.
  - Rec for Q1 only: a. Q2 is not a vote.
  - Example: card 'add paste key' plans src/paste.rs (not written yet), relies on clipboard.rs, and when done made paste.rs at commit abc.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *plans link*: From a planning card to a file it will create or change. The file may not exist yet.
  - *made link*: From a done card to what the work produced.
  - *pinned*: fixed to the version at that moment.
  - *hylla:// mention*: A link you type inside a card's text, like a web link.
  - *refers to*: context, never a dependency; picker links write `refers_to` edges per DL-655, including links to files.
- **Q:** Are 'plans' and 'made' their own links, apart from DEPENDS ON, so the three never overlap? DL-466 item 5 still stands, except its audit sentence. Picker-link storage is settled separately below.
- **Ruled:** "Planning items point at the files they plan to create or change … done items point at what was actually made" (DL-466 item 5). DL-467 item 3: BLOCKED BY and DEPENDS ON never overlap.
- **Not ruled:** whether plans and made overlap DEPENDS ON. Your test: "if it could mean another board item, then we would have two types of edges doing the same thing".
- **The real difference:** a plans target may not exist yet; a DEPENDS ON target must (DL-467 item 2). `made` is pinned ([F3](#f3)).
- **Code:** an attachment needs an absolute, existing file (`AttachmentFile::probe`, [attachment.rs](crates/hylla-work/src/attachment.rs)), so it cannot hold a planned file. `RefersTo` is "context a writer pointed at, never a dependency" ([lib.rs](crates/hylla-work/src/lib.rs)).
- **Options:**
  - **a** Three separate links: DEPENDS ON, plans and made.
    - *Means:* DEPENDS ON: relies on it as it is now, must exist. plans: will create or change, may not exist yet. made: what was produced, pinned.
    - *Costs:* Three link kinds to build and show.
    - *Opens or blocks:* Each link keeps one rule. The card can show planned and made side by side. Feeds the decision chain (B13).
  - **b** One link kind, with a field saying relies on, plans or made. → changes [B4](#b4)
    - *Means:* One link kind; a field says relies / plans / made.
    - *Costs:* 'Must exist' then depends on the role, so one link carries two rules.
    - *Opens or blocks:* Changes B4: its storage must allow targets that do not exist yet, for the plans role. Pick it if plans and DEPENDS ON feel like one thing to you.
- **Q2 ruled (DL-644/650/655):** the picker writes structured `links` beside the body, not corpus `refs`. Markdown displays the link; it is never parsed back. Each written card/comment link also writes a `refers_to` edge. A card edit opens added edges and closes removed edges atomically with the edit; an unchanged edit writes nothing. A file link pins its start/end lines to the commit and adds an attachment pointer, with the existing warned copy rule for files outside the project. Linking, recipients and execution prerequisites stay separate. This does not choose Q1's plans/made representation.
- **Debaters:** All three had plans and made. None had DL-467.
- **Best practice:** `made` is like GitHub's Development links (pull request or branch → issue), which sit apart from issue dependencies ([GitHub](https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/linking-a-pull-request-to-an-issue)).
- **Rec for Q1: a.** Keep DEPENDS ON, plans and made as three separate links. Show planned and made side by side; judging stays in your workflow ([U3](#u3)).
  - *Why:* plans may not exist yet, DEPENDS ON must, and made is pinned. GitHub keeps made-style pull request links apart from issue dependencies. The designers had plans and made, but before DL-467.
- **Needs you:** Question 1 only: do plans and DEPENDS ON feel like two links doing one thing? If yes, b.
- **Missing to decide:** Q1's representation. Q2 is answered by DL-644/650/655, not reopened.
- **Card:** `251f7ce2`.
- **Unblocks:** Wave 2, the one data step: plans and made as their own links. Wave 5 shows them side by side on the card.
- **Shapes:** [B13](#b13), [Q4](#q4)

<a id="b7"></a>
### B7 · Card kinds and fields (board Q22 e)

- **In short:** What is asked: one list of card kinds and columns for all projects, or global defaults a project's .hylla/ folder may override? And which kinds ship by default?
  - Question 1: a one global list · b (Rec) global defaults, a project may override.
  - Question 2: 2a (Rec) ship seven kinds: question, note, command, attention, work, decision, finding · 2b the seven plus notice · 2c your own list.
  - Which card kinds exist, and which fields every card has.
  - Today card kinds are your declarations in settings.db, shipped as question, note, command and attention; no decision kind. (The '8 kinds' in the code are internal node kinds such as run, card, comment, question, answer, outcome, branch; not all are card kinds.) Phone alert titles are fixed in code ('Hylla has a question').
  - Ruled: kinds are colour coded (DL-452 item 3); columns are declared (DL-336 item 4).
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *kind*: The type of card: question, note, command, decision…
  - *declared*: set by you in settings, not built into the app.
  - *.hylla/ folder*: a project's own settings folder inside its repo (P7).
  - *alert heading*: The title of a phone notification.
  - *receipts*: who has received the card. *seen*: who has opened it.
  - *embedding state*: whether the card has been made searchable by meaning (B14).
  - *Wave 2 / Wave 5*: build stages; Wave 5 comes after the .hylla/ import exists.
- **Ruled:** kinds are colour coded (DL-452 item 3); card colour from the theme (DL-452 item 2); columns declared (DL-336 item 4).
- **Ruled since:** DL-595 item 5 (a card Info fold: created, changed, archived, column since, key and uuid, history); DL-582 item 2 (thread-entry labels are yours, declared and colour-coded).
- **Code:**
  - Card kinds are declared rows in settings.db (`board_card_kinds`, seeded question, note, command, attention; no decision). `WorkNodeKind` lists internal node kinds ([lib.rs](crates/hylla-work/src/lib.rs)).
  - Phone alert headings are compiled per `NotifyHeading`: Question = `NTFY_TITLE` ("Hylla has a question"), Attention ("A terminal needs you"), LongCommand ("A command finished") ([notify.rs](crates/hylla-mcp/src/notify.rs)). Choice by kind exists; the wording is compiled.
- **Options:** **a** one list of card kinds and columns, the same for every project · **b** default kinds and columns for every project; a project's .hylla/ settings folder may change them for itself ([P7](#p7)).
  - *Means (a):* Every project uses the same kinds and columns.
  - *Costs (a):* A project that needs another kind changes it for all.
  - *Opens or blocks (a):* Simplest.
  - *Means (b, Rec):* Defaults for all; a project's .hylla/ folder can change them for that project.
  - *Costs (b):* The override waits for the .hylla/ import (P7). Global kinds in Wave 2; override in Wave 5.
  - *Opens or blocks (b):* Avoids Tillsyn's trap: its kind list was frozen per project, and changing it needed a fresh database.
  - **2a** Ship seven default kinds; they are question, note, command, attention, work, decision and finding.
    - *Means:* Question 2, which kinds ship as defaults. A new install has these seven. All three designers listed them.
    - *Costs:* None lasting: kinds are declared, so you can add, rename or remove any later in settings (DL-452, DL-312).
    - *Opens or blocks:* Adds the kinds today's code lacks: note, command, attention and decision. Today a note is posted as a question. B13 needs the decision kind.
  - **2b** The seven, plus notice.
    - *Means:* Question 2. Person's addition: an eighth kind, notice. The file does not say what a notice card holds that a note does not.
    - *Costs:* One more kind to show and colour.
    - *Opens or blocks:* Nothing else changes.
  - **2c** Your own list.
    - *Means:* Question 2. Write the kinds you want in the comment field.
    - *Costs:* None.
    - *Opens or blocks:* Your list ships instead.
- **Debaters:** All three: b. Kinds: question · note · command · attention · work · decision · finding (Person adds notice).
- **Rec: b + 2a.** Global default kinds and columns, which a project's .hylla/ folder may override; ship the seven kinds above.
  - *Why:* b. All three designers chose it. In Tillsyn the kind catalog was 'baked once and frozen for the project's lifetime', and changing the template needed a fresh database. 2a: all three designers listed these seven; notice can be added any time, since kinds are declared. Also: alert title text is set per kind, not compiled; every card carries kind, colour, times, author {uuid, name}, seen, sent to, receipts, embedding state.
  - Fields every card has: kind · colour · when made and last changed · author (id and name) · who has seen it · who it was sent to · receipts · whether it is embedded (searchable by meaning).
  - Alert heading text declared per card kind.
  - Global kinds land in Wave 2; the `.hylla/` override in Wave 5.
- **Tillsyn:** a closed 12-value enum that "needed a fresh DB" to change ([BD] §6).
- **Card:** `192b5d09`.
- **Answered (DL-534 item 6)**, card 373fff9b item 3e. Your words: "we want sensible defaults, being what Tillsyn had and we discuss. Users can customize by project and other things".
  - Kinds start from Tillsyn's set as sensible defaults, are discussed with you, and are customised per project. This matches question 1 b.
  - It is not Rec 2a (ship seven kinds now). The list comes from the talk.
- **Already ruled, missing from this box (DL-406):**
  - Status is separate from attention.
  - Status labels: Backlog · Ready · Running · Blocked · Needs you · Done · Skipped · Failed; editable over the declared names.
  - Attention is a separate 3-level badge: Blocking (from links, with a count), Question, Notice; sorted in that order, word plus icon.
  - **Flag:** DL-406 names the status "Needs you"; DL-531 calls the first column "Waiting on you". Which word does the app show? **Needs you.**
- **Open, not in any DL — card title prefixes.** Your words in chat:
  - "anything that needs a "command" from me should be "C:" "Q:" is question, "N:" is note", with numbers for priority.
  - A card that only informs is labelled "note" or "attention", never "question".
  - Today's cards use QUESTION: / NOTE: / ATTENTION:. Record the Q:/N:/C: form as a ruling, or keep today's words? **Needs you.**
- **Unblocks:** Wave 2, the one data step: card kinds and fields for all projects. A project's own `.hylla/` changes come in Wave 5.
- **Depends on:** [P7](#p7) — DL-491 item 4: your local settings win, so a project's imported kinds never override your global ones.
- **Shapes:** [B14](#b14), [B18](#b18), [Q4](#q4), [B19](#b19), [B13](#b13), [B20](#b20), [B21](#b21), [U3](#u3)

<a id="b8"></a>
### B8 · What you can send (board Q22 a-c)

- **In short:** What is asked: three small choices: one target per send or several; do unsent drafts stay out of the board file; does an answer close a question?
  - What you can do with a card is ruled, and it blocks release: make, edit, move, comment, attach, archive, @-send (DL-414 item 4).
  - Three small choices are left.
  - 1: one target per send, or several?
  - 2: where does half-typed, unsent text live?
  - 3: what closes a question?
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *send*: Address an entry through structured recipients: the picker for people, `to` for agents. Only those receive it; body text never routes (DL-636).
  - *target*: Who a sent card goes to: the orchestrator, a running agent, or a user.
  - *orchestrator*: The main agent that plans and dispatches work.
- **Ruled:** make, edit, move, comment, attach, archive, `@`-send; "It blocks release" (DL-414 item 4).
- **Options:** a1 each send goes to one person or agent / a2 one send may go to several · b1 drafts stay in the board file, marked "unsent" / b2 unsent text never enters the board file · c1 an answer closes a question, a comment does not / c2 someone closes it by hand.
  - **a2** → changes [I6](#i6)
  - **b1** → changes [B9](#b9), [B14](#b14), [B15](#b15)
  - *Means (a1, Rec):* Each send goes to one name.
  - *Costs (a1):* Two sends to reach two people.
  - *Opens or blocks (a1):* The Send button can name its one target clearly (I6).
  - *Means (a2):* One send, many names.
  - *Costs (a2):* More to show and confirm.
  - *Opens or blocks (a2):* Changes I6: the Send button must name every target.
  - *Means (b1):* Drafts live in the board file, with an 'unsent' flag.
  - *Costs (b1):* Every agent read, embedding and search must filter them out.
  - *Opens or blocks (b1):* Changes B9 (drafts across devices), B14 (embeddings) and B15 (search).
  - *Means (b2, Rec):* Drafts live outside the board until sent.
  - *Costs (b2):* Drafts need their own place (B9).
  - *Opens or blocks (b2):* Agents, embeddings and search can never see a half-typed draft, by design.
  - *Means (c1, Rec):* Replying with an answer marks it closed; a comment does not.
  - *Costs (c1):* None noted.
  - *Opens or blocks (c1):* Clear rule for agents.
  - *Means (c2):* Someone marks it closed.
  - *Costs (c2):* Questions stay open by mistake.
  - *Opens or blocks (c2):* None noted.
- **Debaters:** All three: a1, b2, c1.
- **Required: a2, b2, c1.** One send may have several structured recipients; unsent text never enters the board file; an answer closes a question (DL-534, DL-636).
  - *Why:* recipients are explicit, and half-typed text stays away from agents, embeddings and search by construction, not by a filter.
- **Card:** `192b5d09`.
- **Answered (DL-636, DL-637, superseding DL-534 item 6's typed addressing):** one send may address several recipients, never an unintended one.
  - The app's picker and agents' `to` field are the only routing inputs. Parsing remains (DL-639); an at-sign name in Markdown is not a second addressing route and cannot refuse a write.
  - Links and section tags need structured JSON for agents and a picker for people. A short key sequence should open file/card/person/agent choices; continuing normal typing dismisses it without colliding with natural Markdown or link syntax. The keys, syntax and package choice remain open.
  - Agent presentation remains open: the developer leans toward full received content with name/tag markers and a count, rather than a snippet alone. Parent-card or board context is fetched only when needed and authorized; this does not settle a payload API.
  - Store stable recipient ids; show To: and Respond / Respond all from that data. Reusable names do not transfer past entries or unresolved work to a new agent.
  - b2: agents never see text you saved but did not send.
  - c1: an answer closes a question; a comment does not.
- **Also ruled since:**
  - You create cards (title, Details, column, '+ attach') and comment on any card, on desktop and phone, through the SAME composer as the answer box (DL-540 item 3).
  - The thread is comments. The input box writes a comment, stays pinned at the bottom while the thread scrolls, starts as one line, grows only to a cap, and folds with the ONE up/down arrow at the right edge that Details and each comment also use (DL-546 items 1-2).
  - Text padding is fixed in the shared components (card 28bf1880).
  - The shared composer owes an unobtrusive **Raw / Rendered** Markdown preview on desktop and phone (card `7c063522`). Switching views keeps the unsent text and selected recipients; preview never sends or changes routing. Existing support is unverified, not assumed absent.
  - Acceptance: type prose, an email and code containing at-signs; switch views, edit again and send to the selected recipients only. Prove draft retention, keyboard/focus behaviour and screen-reader names in the real app; run accessibility and careless-use checks.
  - Every entry has a declared type; watch filters decide notification. A sender cannot silence it with a notify flag (DL-634, amending DL-582 item 1).
  - The reply box is sticky at the bottom; on a phone it starts closed (DL-610 item 4).
  - An open card shows what it holds: its last comment, or Details if it has none (DL-613).
- **Open point:** card 28bf1880 item 2 proposes moving `work.answer` rows to `work.comment` rows (Rec a). The orchestrator read DL-546 item 2 as answering it; you have not answered 2a. Today `WorkNodeKind::Answer` still exists ([lib.rs](crates/hylla-work/src/lib.rs)). Either way, a comment that answers must still close its question (c1). How is it marked?
- **Unblocks:** Wave 3, front end: your card actions: send to structured recipients (DL-636), private drafts, an answer closes a question.
- **Depends on:** DL-625 item 2 — when a card opens, an open question or your unsent draft stays open, never folded.
- **Depends on:** [B23](#b23) — under B23's Label-only, a question is a comment marked "needs you" and your reply closes it, so c1 "an answer closes a question" becomes "a reply closes a needs-you comment". It also settles the open point above (card 28bf1880 item 2).
- **Shapes:** [B9](#b9), [I6](#i6), [I4](#i4)

<a id="b9"></a>
### B9 · Half-typed card text across devices (board Q22 d)

- **In short:** What is asked: should half-typed card text follow you between desktop and phone before release, or stay per device for MVP?
  - Half-typed card text: should it follow you from desktop to phone?
  - Wanted, timing open (DL-422 item 4). Whether it comes before release is to be researched and answered before release.
  - DL-456 item 6 says: 'Cards owe the same live sharing and do not have it.'
  - Today the app has two separate draft stores, and each device keeps its own.
  - Already on the pre-release 'should we actually do this?' list (card dbd81b09).
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *draft*: Text you typed but have not sent.
  - *desktop-held*: The text lives on the desktop; the phone edits it live, the way the terminal works today.
- **Ruled:** "Wanted, timing open" (DL-422 item 4). "Cards owe the same live sharing and do not have it" (DL-456 item 6).
- **Already parked:** "typed text held on the desktop and shared across devices, for the board and all communication" is item 2 of the pre-release "should we actually do this?" list (card `dbd81b09`; not re-checked).
- **Code:** two draft stores: `modules/editor/lib/drafts.ts` and [fieldDraft.ts](app/src/lib/fieldDraft.ts).
- **Options:** **a** drafts follow you between devices, before release; the desktop holds the draft and whoever is typing has control, as the shared terminal does today · **b** each device keeps its own drafts for MVP.
  - *Means (a):* Start a card on the phone, finish on the desktop. Control follows whoever is typing.
  - *Costs (a):* New work, built after S2 (open files shared across devices).
  - *Opens or blocks (a):* Meets DL-456 item 6 fully, if drafts count as card sharing.
  - *Means (b, Rec):* Each device keeps its own drafts. The two draft stores become one now.
  - *Costs (b):* A draft on the phone does not show on the desktop.
  - *Opens or blocks (b):* May not be enough for release if you say drafts are 'card sharing'.
- **Debaters:** Foundation: a. Path: b. Person: b until you say; a when built.
- **Rec: b now:** each device keeps its own drafts, and the app's two separate draft stores become one now. Build a after [S2](#s2) if you say so. Unsent text stays out of the board file ([B8](#b8) b2). **Needs you:** is a half-typed card "card sharing" under DL-456 item 6?
  - *Why:* b now, and merge the two stores now; build a later if you say so. Path chose b; Person b until you say; Foundation a.
- **Card:** `192b5d09`.
- **Answered (DL-456 item 6; DL-635):** typed card text is shared live. An edit from an out-of-date view is refused with “changed on the other device”, preserving the typed text; DL-534's last-keystroke rule cannot authorize a stale overwrite.
  - This replaces this box's Rec b (drafts kept per device). Live draft conflict handling must obey stale-edit refusal; no merge engine is selected here.
  - Offline Send queues and sends on reconnect, then confirms by push (DL-635). Card 15ba2208 carries the wider communication work.
- **Unblocks:** Wave 6: typed card text shared across devices without losing stale edits.
- **Depends on:** DL-625 item 2 — when a card opens, an open question or your unsent draft stays open, never folded.
- **Shapes:** none

<a id="b10"></a>
### B10 · Card rules

- **In short:** What is asked: can a parent card finish while a child is open? What happens when you delete a card another project waits on? (Plus: accept the agreed card rules.)
  - Rules for moving, archiving and deleting cards. Waiting 'for the projects talk' since DL-424 and DL-426.
  - Agreed by all three designers (accept or object): a card moves under a new parent only within the same level; across levels, only you can do it. Agents archive, never delete. You delete, with a confirm. A card that other cards point at can only be archived.
  - Under your L1 answer a (project › branch), 'the same level' means the same branch of the same project. Cards nest freely inside it. Moving a card to another branch or project is yours alone.
  - If you switch L1 to c: a sub-project, and a card with its sub-cards, become levels too. Moving a card to another sub-project then needs you. Not settled: whether moving a card from under one parent card to another crosses a level. Q1 and Q2 do not change.
  - Q1 for you: can a parent card finish while a child is still open? 1a no, the parent waits on each child (Rec) · 1b yes, 'child of' is grouping only.
  - Q2 for you: with one file per project (B1), deleting a card that another project waits on is not caught today. What should happen? 2a refuse the delete (Rec) · 2b allow it and flag the far card.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *parent / child*: a card filed under another card.
  - *re-parent*: Move a card under a different parent.
  - *level*: under your L1 answer a, a project or one of its branches. Cards are not levels. (L1's Rec c would add sub-project and card steps.)
  - *archive*: hide it; it stays stored and readable.
  - *delete*: close it for good; views of earlier times still see it.
  - *'still referenced' refusal (StillReferenced)*: today's delete code refuses to delete a card while another card in the same file still links to it.
- **Ruled:** parent-finish and re-parent wait "for the projects talk" (DL-424 Open). Delete-with-approval "to be discussed" (DL-426 item 3).
- **Options:**
  - **1a** A parent cannot finish while a child is open.
    - *Means:* Hylla adds a BLOCKED BY wait from the parent to each child. The parent cannot move to done while any child is open; the refusal names the child.
    - *Costs:* Automatic waits appear on the board.
    - *Opens or blocks:* A parent is held by its open children, and only one link kind ever holds a card back. Tillsyn also gated a parent's completion.
  - **1b** A parent can finish with open children: 'child of' is grouping only.
    - *Means:* No check on children when a parent moves to done.
    - *Costs:* No guard; open work can sit under a finished parent.
    - *Opens or blocks:* Simplest. Still only one link kind holds a card back.
  - **2a** Refuse deleting a card another project waits on.
    - *Means:* The delete is refused, naming the project that waits on it.
    - *Costs:* Hylla must search other project files on every delete (a reverse lookup); not measured whether that is fast enough.
    - *Opens or blocks:* No wait is ever left pointing at nothing.
  - **2b** Allow the delete, and flag the far card.
    - *Means:* The delete goes through. The other project's card shows 'blocker deleted', and its moves are refused until you fix the wait.
    - *Costs:* A dangling wait you must clean up.
    - *Opens or blocks:* Deletes stay fast; no search across project files.
- **Rec: 1a + 2a.** A parent cannot finish while a child is open; deleting a card another project waits on is refused. Plus the agreed rules below, which all three designers agree on.
  - *Why:* 1a is a lean: if a parent should be held until its children finish, the hold goes through BLOCKED BY, so 'child of' never becomes a second wait. Not offered: 'child of' itself blocking the finish, which is two links doing one thing, the Tillsyn mistake you named in DL-467. Pick 1b if you do not want that guard. 2a never leaves a dangling wait, if the reverse lookup is fast enough.
  - re-parent only inside a level (under your L1 a: inside one branch); across levels only you;
  - agents archive, never delete;
  - you delete, with a confirm;
  - a card that blocks another card, or is referenced by one, can only be archived (today's delete code already refuses this, with its 'still referenced' error, `StillReferenced`);
  - under DL-467 item 2 no card can be depended on.
- **The guard is file-local:** the delete code (`retire_card`) gives its 'still referenced' refusal only for links into the card from its own work.db. With [B1](#b1) and cross-project blockers ([B3](#b3)), a card blocking another project's card has no incoming edge in its own file, so its delete would succeed and leave a dangling blocker. Rec: refuse deleting a cross-project blocker (needs the reverse lookup, not proven fast); else the far anchor shows "gone" and the gate refuses with "blocker deleted".
- **Needs you — a parent cannot finish while a child is open?** Done through 'child of' itself, that would be a second wait beside BLOCKED BY: two links doing one thing. So either a parent's finish waits through BLOCKED BY (a wait made automatically on each child), or 'child of' only groups cards, with no check. Lean: the first.
- **Tillsyn:** gated parent completion ([BD] §6).
- **Missing to decide:** Not measured: whether the reverse lookup across project files is fast enough.
- **Whose card may an agent change? — open:** [L5](#l5) separates ownership from level-based reach. Decide whether moving, re-parenting or archiving another agent's card needs the owner, the orchestrator above, or you. Text edits still follow [K8](#k8)'s approval and history requirements; permission to move is not permission to rewrite.
- **Unresolved work (DL-636):** work that depends on an unresolved item stays blocked until the workflow and board declarations' resolution condition is met. The block survives restart. A column named Done or an archive action is not a universal release.
  - Keep BLOCKED BY waits distinct from code reliance (DL-469). This ruling does not choose automatic waits for every parent-child grouping.
  - Recovery, reassignment and escalation obey declared permissions; a caller denied recovery cannot release dependent work by moving the card. The declared resolution must actually be met.
- **Card:** `8b5adad3`.
- **Unblocks:** Wave 3, front end: declared card rules and named move refusals; automatic parent-child waits remain a separate choice.
- **Depends on:** [B2](#b2) — under B2 b a branch move is only a field; moving to another branch is yours alone, so that field write is guarded.
- **Depends on:** [B23](#b23) — B23 adds re-parenting (Move under…) and re-hanging an entry; both follow this box's 'only inside a level' rule, and delete must collect replies too.
- **Shapes:** [B16](#b16), [B18](#b18), [B13](#b13)

<a id="b11"></a>
### B11 · The board view

- **In short:** What is asked: do you accept this board layout: one project at a time, a path line, branch buttons, one row per sub-project?
  - What the board screen looks like.
  - Ruled: cards are listed by last update, newest first; any new activity moves a card to the top, even one you dragged; a new card starts on top; pinning keeps a card at the top, nowhere else (DL-616 item 1, DL-619 items 2-3). A card opens inside the board (DL-460).
  - The question: do you agree to this layout?
  - Example: top line '● hylla › work/ka › card'; chips 'All · main · work/ka'; a row 'app · 2 need you'.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *path line*: A line at the top showing where you are: project › branch › card.
  - *●*: The project's colour marker, so you can tell projects apart at a glance (S7).
  - *branch chips*: Small buttons to show all branches or one.
  - *sub-project row*: One line per sub-project with how many cards need you.
- **Ruled:** by last update, newest first; a new card starts on top; new activity always moves a card to the top, even a dragged one; pinned cards sit above the rest, at the top only, ordered by newest activity (DL-616 item 1, DL-619 items 2-3; amends DL-452 item 1 and DL-574 item 2's default sort). A card opens in place (DL-460).
- **Ruled since (the board redesign):**
  - Waiting on you is the first column on the left. No separate block (DL-531, which supersedes DL-517 item 2).
  - Columns reorder and hide on every device; cards drag within and between columns (DL-531 items 2-3). A dragged place holds only until the card's next comment, message, answer or other change (DL-619 item 2); pinning is the only way to keep a card from moving (DL-619 item 3).
  - Phone: one column at a time, swiped like Trello, with a peek of the next column (DL-531, DL-535 item 9).
  - iPad: laid out like Trello's iPad app. Desktop: the column count follows the panel size, not the window (DL-531).
  - A focused card takes the board's whole space, with no nested-box look. Search, sort and filters sit in a sticky menu that folds behind a '>' / down-arrow control (DL-534 item 4, amends DL-517 items 1 and 3).
  - One up/down fold arrow at the right edge, everywhere (DL-546 item 1).
  - The label is "Details" (DL-532). The header and Details show once (DL-521 item 11).
  - The header hides on scroll; card actions are one ⋯ at the right of the open card's header, on every size (DL-610 item 1, amending DL-434 item 2); status is coloured and tappable (DL-434).
  - DL-583: an open card takes the whole board space, under "< card title".
  - DL-605: an open card fills its whole container, nothing expanded until you ask.
  - DL-607: on a phone, the open card's title bar replaces the "Board" bar.
  - DL-610: one ⋯ at the right, Details touching the header, folding sections, a sticky reply box.
  - DL-613: an open card shows its last comment, or Details if it has none.
  - DL-556: the phone has no top bar and one collapsible board search.
  - DL-557: the board's sticky header holds Board, New card and a search icon that expands.
  - DL-564: a folding section opens from its whole bar; the phone board keeps its column peek.
  - DL-574: board control in seven calls, all talk through the board, no setting changed without your yes. Its item 2 "Your order" default sort is replaced by last update, newest first (DL-616 item 1); its pinned-on-top stays (DL-619).
- **What Waiting on you holds (your rule, card f7b4ba6c):** every card meant for you (question, note, attention, status) goes in Waiting on you and stays only while it needs your answer or action; the orchestrator then moves it to where its work is (DL-561).
  - You want a separate notices column. Columns are a declared list with a "needs you" flag; columns are yours to add, rename, reorder, hide and remove, with Drafts as a default (DL-568); the board MCP makes each change only with your "yes" answer (DL-596 item 2, DL-597 item 1); whether an app screen can is not checked.
- **Required, card 7e976624:** a paired phone has full board access (DL-570), with project data retained locally by default and only changes exchanged on reconnect. Users may exclude projects, columns/archive or applets, or choose lazy loading. Setup requires storage-cost acceptance; files and attachments are opt-in. Live card/comment typing crosses devices; stale edits fail with text kept. Offline Send queues for reconnect and confirms by push. These requirements do not select raw database replication.
- The options below cover only what is still open: the path line, branch chips and sub-project rows.
- **Options:**
  - **a** Accept the layout.
    - *Means:* One project at a time; a path line '● hylla › work/ka › card'; branch chips All · main · work/ka; one row per sub-project, e.g. 'app · 2 need you'.
    - *Costs:* None noted.
    - *Opens or blocks:* Branch chips need B2 b (cards stay on main's board). Sub-project rows need P3 (sub-projects).
  - **b** Object, and describe the layout you want.
    - *Means:* Your words replace the Rec.
    - *Costs:* Depends on your words.
    - *Opens or blocks:* None.
- **Rec: a.** One project at a time · a path line `● hylla › work/ka › card` · branch chips All · main · work/ka · one row per sub-project: "app · 2 need you".
  - *Why:* All three designers agree. Tillsyn had a similar 'project › branch › card' path line, and the comparison recommends keeping it.
- **Tillsyn:** a "path: project -> …" line (Tillsyn D7).
- **Card:** `8b5adad3`.
- **Unblocks:** Wave 3, front end: the board view: one project at a time, the path line, branch buttons.
- **Depends on:** [S1](#s1) — 'one project at a time' is S1's per-device active project.
- **Depends on:** [L1](#l1) — L1 side question 3 recommends the path line 'hylla › work/ka › fix paste'; it gains a sub-project step only under L1 c.
- **Depends on:** DL-625 item 2 — when a card opens, an open question or your unsent draft stays open, never folded.
- **Depends on:** [B23](#b23) — how a sub-card shows on the board (Own-tile or Inside-only) and what activity deep inside a card lifts (Lift-above or Lift-own).
- **Shapes:** [B20](#b20), [B21](#b21), [B22](#b22)

<a id="b12"></a>
### B12 · The board graph view, and one step into code

- **In short:** plan the board graph and one step from card to code, with two explicit access exceptions still to decide. Graph look and interaction require the developer's pick from several screenshot options on desktop and phone, over repeated rounds (DL-674); the temporary prototype is not design acceptance.
- **Visual and interaction acceptance (DL-674):** compare preserved earlier visual evidence before changing the glow; amplify it, never reduce it. Pan and zoom must not accidentally grab nodes or edges; controls minimize well. Show nonmodal inspection options, including candidate desktop double-click and iOS long-press for node/edge information and connected nodes, without treating those gestures as selected. Card `89d1c7c0` holds the design rounds. Keep navigation repairs separate from look/gesture redesign.
  - Ruled: the board has its own graph view (DL-466 item 6). From a card, the real code is one step away, on desktop, phone and to agents (DL-467 item 5).
  - Today: the graph page has no board; nothing opens a code node in the editor; every data change redraws the whole graph.
  - Example: tap 'fix paste', tap its link, and the editor opens paste_handler at its line.
  - The build plan (a, the Rec) is agreed by all three designers.
  - Exception 1: may agents take two steps for a uuid-only link? e1a yes · e1b no, resolve it first (Rec).
  - Exception 2: if the F7 test fails, may links reach only the file until D3? e2a yes (Rec) · e2b no links to code until then.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *graph page*: the app's existing screen of nodes and links; the phone loads the same page.
  - *home view*: Where a thing normally opens: code in the editor, a file in the viewer.
  - *anchor*: A stand-in node holding the address of a thing in another file (F1).
  - *MCP read tools*: hylla_card_get reads a card; hylla_node_full reads a code node. Agents use them.
  - *uuid-only link*: a link that knows a node only by its version id, not its address.
  - *F7 test*: checks that a function keeps its id when code is re-read.
  - *D3*: the planned fix to which function owns a doc comment.
  - *F1 / F5*: the decisions on how a link crosses files (F1) and one shared way to walk every graph (F5).
- **Ruled (not asked):** "The board has its own graph view" (DL-466 item 6). It "connects board items to the real nodes they depend on in other graphs, and moving from a board item into the real code, on desktop, phone and over the MCP, takes one step" (DL-467 item 5).
- **Code:**
  - Every data change remounts the canvas (store.ts `setView` bumps `revision`; GraphPage `key={revision}`).
  - No board source on the graph page (keyword search; not proven).
  - Nothing opens a node in its home view: `NodeDetailPanel` only re-selects the peer node; no open-in-editor action found in app/src/features (keyword search).
  - The board UI shows no `refs` at all (no match in app/src/features/kanban).
  - `NodeFullParams` needs `artifact_id`, `branch` and a path id ([read.rs](crates/hylla-mcp/src/tools/read.rs)); a uuid-addressed ref (`CorpusTarget::Uuid`) has no path id to pass.
  - The phone loads the full desktop app (`PhoneDesktop.tsx` imports `@/app/App`), so one graph page serves both.
- **Options:**
  - **a** The build plan, listed point by point under the Rec.
    - *Means (a, Rec):* Five parts: a code / board switch on the graph page; links to other files show as marked points (gone, changed…); one tap opens the code at its line, or the file or paper; agents get exactly what the read-node tool needs; the graph updates in place instead of redrawing.
    - *Costs:* The opener and the in-place update are new work.
    - *Opens or blocks:* Depends on F1 (how a link crosses files) and F5 (one way to walk every graph).
  - **e1a** Exception 1, yes: agents may take two steps for a uuid-only link.
    - *Means:* Agents resolve the id first, then read the code.
    - *Costs:* Breaks 'one step' for agents.
    - *Opens or blocks:* Needs your yes as a change to DL-467 item 5.
  - **e1b** Exception 1, no: agents keep one step.
    - *Means:* A uuid-only link is resolved to its address before the agent gets it (`hylla_card_get` returns what `hylla_node_full` takes). One it cannot resolve is refused, loudly.
    - *Costs:* The card read must look the id up first. not proven: that every uuid can be looked up (F4).
    - *Opens or blocks:* Keeps DL-467 item 5 as ruled; no change to the ruling.
  - **e2a** Exception 2, yes: file-only links until D3.
    - *Means:* Only if the F7 test fails: one tap lands on the file, not the function, and the screen says so. When D3 lands, links reach the function.
    - *Costs:* Narrows DL-467 item 5 for a time.
    - *Opens or blocks:* Card links to code still work, one level coarser. Needs your yes.
  - **e2b** Exception 2, no: no links to code until D3.
    - *Means:* Only if the F7 test fails: DEPENDS ON to code waits until the D3 fix lands and the F7 test passes.
    - *Costs:* No card reaches code at all for that time.
    - *Opens or blocks:* DL-467 item 5 is never narrowed, but it is unmet meanwhile.
- **Rec: a + e1b + e2a.** The build plan below. Agents keep one step: a uuid-only link is resolved first, or refused. If the F7 test fails, links reach the file until D3, and the screen says so.
  - *Why:* The plan reuses the existing graph page, which the phone also loads, so one build serves both. All three designers agree, adjusted to DL-467. e1b keeps your ruling as it is. e2a keeps links working while the code ids are fixed; e2b would leave cards with no link to code at all.
  1. The existing graph page gains a switch between code and board. Nodes are labelled by their titles; each link is labelled with its real name (e.g. relies on).
  2. Links into other files (anchors) show as marked points with their state, such as gone or changed ([F3](#f3)).
  3. One tap on an anchor opens the real thing where it normally opens: the code at its lines in the editor, or the file, or the paper. The app already knows each code node's file (`locator.file_path`). This opener is new work.
  4. For agents: reading a card (`hylla_card_get`) already returns its code links. It will return exactly what the read-code tool (`hylla_node_full`) needs. A link known only by its version id is looked up first, or refused. One call from a card to the code.
  5. DEPENDS ON links to code land in Wave 2, after the [F7](#f7) test passes ([B4](#b4)). Plans and made links open the file until Hylla runs on its own code (dogfood) (DL-466 item 5). While a link can only reach a file, the screen says so.
  6. First fix: the graph updates in place, instead of redrawing from scratch on every change.
- **Needs you:** both exceptions touch your ruling DL-467 item 5 ('one step from card to code'), so only you can pick (DL-348 item 11). Exception 1: e1a or e1b (Rec e1b keeps the ruling as it is). Exception 2: e2a or e2b (Rec e2a narrows the ruling for a time, only if the F7 test fails).
- **Missing to decide:** your pick on each exception. e2a narrows a ruled requirement for a time, so only you can choose it (DL-348 item 11).
- **Ruled since:** DL-523 (2026-10-05, board card 103ce9ea) settles how the graph view looks and works: the board defaults to a left-to-right lineage flow, switchable to a force graph; code defaults to a force graph; everything much better styled in our themes; the prototype is a test page in the app on the real graph code; the code tab is view-only for now. It does not answer e1 or e2 above; those still need you.
  - Names: "Graph" (free) and "Flow" (layered) (DL-523 item 8).
  - Your words on card 6e500426: one engine fed different data; Flow reuses the graph view (DL-546); the code graph's look is what you mean; a nice glow and iridescence on nodes; a demo to show it.
  - **Clash with DL-469 and DL-471 (hover):** DL-523 item 3 says "Hover lights the chain with a small popover". DL-469 item 3 says nothing happens on hover in any graph; DL-471 keeps that for graph nodes. DL-523 names no supersession. By number DL-523 is newer and wins (HYLLA: most recent wins), but it contradicts your 2026-10-02 words, so confirm. See [Already decided](#already-decided). **Needs you.**
- **Questions on card 0c85398c** (it absorbed card 2007dba3 items 2 and 4):
  1. Open: fix the slow board code first (D: read positions once, no redraw per zoom, one layer for boxes and one for edges), and move to one canvas (A) only if counted work says so?
  2. Answered: ELK removed (DL-616 item 2): no ELK layout, option, comparison or dependency; this supersedes DL-523 item 9.
  3. Answered: no shader layer. The board Graph moves onto the Code graph's renderer, which brings the glow you asked for (cards 6e500426, 398c3714).
  4. Answered: cosmos goes to the latest stable older than 72 hours (DL-593 item 2). Main has not moved yet.
  - Measured on the card: two cosmos.gl wrappers; the real graph view ignores the theme.
- **Ruled (DL-617, extending DL-494 item 1):** the prototype's Code tab shows a fresh structural ingest of Hylla, and always the most recent one (your words, cards 6e500426 and 398c3714). The ingest runs in a scratch data dir.
- **Card:** `d0926-owed-work-graph-view-with-blocker-navigation`.
- **Unblocks:** Wave 3, the release point: the board graph view, with one tap from a card into code.
- **Depends on:** [S4](#s4) — 'one tap opens the real thing' follows S4 when the target is in another project: switch that device, open in place, one Back.
- **Shapes:** none

<a id="b13"></a>
### B13 · The decision chain

- **In short:** What is asked: should every new ruling also get a 'decision' card on the board, so the ruled decision-chain view has somewhere to start? And does your DL-336 item 5 move the decisions log itself onto the board?
  - Ruled: from a decision card you can see at once the chain of cards, files and code it touches, with totals (DL-466 item 7).
  - The chain needs a starting card for each ruling.
  - Example: decision card 'DL-466' → its child cards → files they plan → functions they rely on → '5 cards open, 3 files planned'.
  - **Needs you**, two questions about your own rulings:
    - Question 1: does every new ruling also get a decision card? 1a (Rec) yes · 1b no.
    - Question 2: your DL-336 item 5 moves the retired planning tool's records onto the board. Does it cover the decisions log? 2a no, the log stays one file · 2b yes, log entries become the decision cards. No Rec: only you know what you meant.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *decision card*: a card of kind 'decision' carrying its DL number.
  - *decisions log*: the file holding every ruling you make, by DL number.
  - *query / live query*: worked out fresh each time, never stored.
  - *hop*: One step along a link.
- **Ruled:** "from a decision on the board, the chain of dependent items, files and nodes it touches, and the total work, can be seen at once" (DL-466 item 7).
- **Options:**
  - **1a** Every new ruling also gets a decision card; the chain is worked out live from it.
    - *Means:* Question 1. Each new ruling gets a decision card. The chain is worked out live from it: child cards → what they rely on and plan → files and nodes. Cards waiting on it are listed apart, as waits. Totals shown; every step not taken is named.
    - *Costs:* Every ruling needs a card as well as its log entry.
    - *Opens or blocks:* Makes DL-466 item 7 work.
  - **1b** No decision cards.
    - *Means:* Question 1. Rulings live only in the log.
    - *Costs:* The ruled chain view has nowhere to start.
    - *Opens or blocks:* Blocks DL-466 item 7.
  - **2a** The decisions log stays one prose file; the decision card only carries the DL number.
    - *Means:* Question 2. DL-336 item 5 (the retired planning tool's records become board rows) does not cover the decisions log.
    - *Costs:* Each ruling lives in two places: its text in the log, its card on the board.
    - *Opens or blocks:* The log keeps working as it does today.
  - **2b** Log entries become the decision cards.
    - *Means:* Question 2. DL-336 item 5 covers the decisions log too: each entry moves to the board as its own decision card.
    - *Costs:* A move of every log entry onto the board, and a new way to read and search rulings.
    - *Opens or blocks:* One place per ruling. No step to forget when a ruling is made.
- **Rec: 1a.** Every new ruling also gets a decision card, and the chain is a live query from it. Question 2: **No Rec**, because it turns on what your DL-336 item 5 meant, which only you can say.
  - *Why:* All three designers agree on 1a; the walk below is theirs, adjusted to DL-467. Waiting cards are kept apart because a wait is not reliance (DL-469 item 1). The designers kept the log as prose because HYLLA §7 keeps records out of the corpus; the board is not the corpus, so §7 does not decide question 2.
  1. A query, never stored.
  2. Start: a card of kind `decision`, carrying its DL number.
  3. Walk: its child cards → their DEPENDS ON and plans targets → files and nodes → after dogfood, the code that depends on those nodes (DL-348 item 3). Cards blocked by it are listed apart, as waits, never as dependants: a wait is not reliance (DL-469 item 1).
  4. Show totals: cards open, files planned, nodes touched, finding cards that plan those files. Name every hop not taken.
- **Needs you:** two calls only you make. Question 1: do your rulings get a decision card each? It adds a step to how you record a ruling, and the log is yours. Question 2: does DL-336 item 5 cover the decisions log? Only you can say what your ruling meant (DL-348 item 11).
- **Missing to decide:** DL-336 item 5 says the records of the old cascade tool (the retired planning tool) become board rows once Hylla runs on itself. Whether that also covers the decisions log is not said: that is question 2.
- **Card:** `251f7ce2`.
- **Unblocks:** Wave 5: the decision chain at file level.
- **Depends on:** [B7](#b7) — the chain starts at a card of kind 'decision'; whether that kind ships is B7's open list (DL-534 item 6).
- **Depends on:** [F9](#f9) — walk item 3 ('the code that depends on those nodes', DL-348 item 3) is F9's consumer finding; F9's reach sets this chain's totals.
- **Depends on:** [B10](#b10) — under B10 1a Hylla adds a wait from a parent to each child; the walk lists children and waits, so a child could show twice.
- **Depends on:** [T7](#t7) — a decision shows its 'total work' (DL-466 item 7); under T7 1a a card links to its audit run, which holds cost and tokens.
- **Depends on:** DL-618 — PLANNING.md is temporary; each item becomes a board card once nothing blocks it, which bears on Q2 and 1a.
- **Shapes:** none

<a id="b14"></a>
### B14 · Board embeddings

- **In short:** What is asked: nothing; it is all ruled. DL-623 item 4: what happens when an embed fails. DL-625 item 4: your override may publish a limited ingest, declared and loud.
  - **Your ruling (relayed by orch, 2026-10-12):**
    - An embed fails loudly at ingest or embedding time, when it happens.
    - A search never refuses. It falls back to keyword plus whatever embeddings did succeed.
    - The search warns you of its limits.
    - Limits come only from your own choices, never from Hylla. Example: a model you picked that cannot embed images, or text in an encoding that model cannot take.
    - You may override a failed ingest, to accept a limited search.
    - Nothing is silent.
    - Recorded on the board: card 'Q: MVP SCOPE…' (0ed8797b), item 5, answered.
  - Neither old option (a: refuse the search; b: keyword only) is what you ruled. Your ruling replaces both.
  - **Ruled since (DL-531 item 6):** board embeddings are OFF by default. The first-run tutorial offers them, with an explanation. While off, the MCP and the app offer keyword search only.
  - Board enrichment is embeddings only for now; full graph enrichment waits for the board graph (DL-531 item 7).
  - Ruled: while on, every card is embedded (DL-466 item 2).
  - Built: board text is embedded at the next vector or mixed search, not on save. On for you, off by default for new users (DL-593 item 1).
  - So saving a card never waits on embeddings. Talk on the board keeps flowing in an outage (your concern, DL-391 item 1).
  - Also agreed: only the card's own text is embedded (title, body, comments, answers), never drafts; the tutorial asks for your route when you turn them on; one embedding engine is reused, not a third.
  - Example: the embedding service is down. The embed step shows an error at once. A later board search returns keyword matches plus the cards that did embed, with a note: "meaning search is partial: 12 cards not embedded".
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *embedding*: numbers made from text so search can find things by meaning.
  - *embedding route*: the provider and model you choose; Hylla picks none (DL-161).
  - *outage*: the embedding service is down.
  - *limited search*: a search that uses keyword plus only the embeddings that exist, and says so.
- **Ruled:** DL-623 item 4 (card 0ed8797b, item 5). A failed embedding fails loudly at ingest; search keeps working on what succeeded and warns; it never refuses for that reason.
  - "Every board item carries vector embeddings by default … The person can turn it off; setup tells them it is on" (DL-466 item 2).
  - "WHEN EMBEDDINGS FAIL, THEY FAIL LOUDLY AND THE PROCESS STOPS" (HYLLA §1). Your ruling keeps the loud failure at embedding time. A search never stops; it warns.
  - A query is never blocked by missing embeddings, and every answer says what failed (DL-490). Your ruling matches it.
  - Hylla chooses no model (DL-161).
- **Code:** board embedding lives in `hylla-work` ([embed.rs](crates/hylla-work/src/embed.rs)). Two other embedding runtimes: `ContentEmbeddingRuntime` and `SummaryEmbeddingRuntime` ([whole-code-quality](.hylla/evidence/2026-10-02-planning/whole-code-quality.md) §2.4).
- **Options:** none open. The old options are kept here only to show what changed.
  - *a (old Rec):* refuse the search loudly. Not chosen: a search never refuses.
  - *b:* return keyword results only and name the gap. Not chosen as written: the search also uses the embeddings that did succeed.
- **Debaters:** none on this ruling. The three debaters argued an older save-time question.
- **Rec: your ruling.** Fail loud at embedding time; a search falls back and warns; you may accept a limited search; nothing silent.
  - *Why:* your words.
  - Embed the item's own text only: title and body; comment, question, answer, outcome text. Never drafts, JSON or anchors.
  - Off by default (DL-531 item 6). When you turn them on in the tutorial or settings, Hylla asks for the embedding route (DL-161: Hylla picks no model). Off stays one tap away.
  - Reuse one of Hylla's two existing embedding engines; never build a third.
- **Missing to decide:**
  - where you override a failed ingest, and how the warning reads on each surface (MCP, app, phone);
  - **Ruled (DL-625 item 4, card 0ed8797b "A"):** your override may publish an ingest without full embeddings, as a declared, loud choice. It is labelled limited and every search on it says so. This amends DL-161 and HYLLA §1's "an ingest with eligible content never publishes vector-less" for this override only.
- **Card:** `251f7ce2`.
- **Unblocks:** Wave 3, Rust lane A: embeddings offered in the tutorial, off by default; while on, embed at search; a failed embed is loud, and a search falls back and warns.
- **Depends on:** [K5](#k5) — valv redacts personal data from every outgoing model call, embeddings included, and fails loud on a look-alike key (DL-624 item 5): card text is embedded redacted, and a look-alike is a new embed failure.
- **Depends on:** [K3](#k3) — if only the app holds valv, hylla serve and CLI embeddings fail while the app is closed; name that failure source.
- **Depends on:** DL-625 item 4 — ruled: your override may publish an ingest without full embeddings, declared and loud; it is labelled limited and every search on it says so (amends DL-161).
- **Shapes:** [B15](#b15), [U7](#u7), [S3](#s3)

<a id="b15"></a>
### B15 · Board search

- **In short:** What is asked: accept: one search engine for every graph, keyword first, meaning search once B14 lands, never mixing raw scores across files?
  - How the board is searched.
  - Ruled: one way to walk every graph (DL-336 item 1); a search never leaves its scope (DL-423 item 6).
  - Scores from different files cannot be compared (RM10 d): raw scores from different files are on different scales, so mixing them ranks results wrongly.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *keyword search*: Finds exact words.
  - *meaning search*: Finds similar ideas, using embeddings (B14).
  - *score*: How well a result matches. Two files score on different scales.
- **Ruled:** "SAME traversal" (DL-336 item 1); a board search never returns content outside its scope (DL-423 item 6). RM10 (d): scores across files are not comparable.
- **Ruled since (your words on the TALK card, 2026-10-12; DL pending):** an agent can search **within one card** and get only what it needs. This is MVP.
  - Today: a board event carries only the one item, and only to the people it is addressed to. But reading a card returns the whole card and its thread, with no search inside it and no "changed since".
  - **Open (for the walkthrough; maybe after MVP, with community input):** how much an agent gets by default when it reads a card: all of it, only what is new, or only what is relevant.
- **Options:**
  - **a** One search engine for every graph; keyword first, meaning once B14 lands; never mix raw scores across files.
    - *Means:* Board and code are searched the same way, by the search code Hylla already has (the hylla-search part). Exact words first, meaning once B14 lands. Results from different files are kept apart or merged by rank, never by raw score.
    - *Costs:* Meaning search waits on B14.
    - *Opens or blocks:* Needs F5 (one shared way to walk every graph). A board search shows only cards; code results appear only when you press a type button (a chip) to ask for them (DL-336 item 2).
  - **b** Object, and describe what you want.
    - *Means:* Your words replace the Rec.
    - *Costs:* Depends on your words.
    - *Opens or blocks:* None.
- **Rec: a.** One search engine for every graph (Hylla's existing search code, hylla-search); keyword first, meaning once [B14](#b14) lands; never mix raw scores across files. A board search shows only cards; code results join in only when you press the type chip that asks for them. That chip is DL-336 item 2's 'unless the caller asked for the join'.
  - *Why:* All three designers agree. Mixing raw scores from different files would rank results wrongly.
- **Ruled since (DL-531 item 5):** the MCP and the app both search the board. One call takes any mix of column, state, a group of either, all, keyword, vector, or keyword and vector mixed, and returns what was asked.
  - Vector and mixed are refused while board embeddings are off (DL-531, its "Broken if" line; [B14](#b14)).
  - "Keyword first, meaning once B14 lands" becomes: keyword only while embeddings are off; mixed when on.
  - Still open, as a technical rule: never mix raw scores across files.
- **Ruled since (DL-560):** prefix on the last word, meaning above the model's threshold, one shared ranking with the corpus, instant filter plus deeper matches.
- **Card:** 889e94d3.
- **Unblocks:** Wave 4: one board search call, MCP and app.
- **Depends on:** [B1](#b1) — with one file per project, a cross-project board search spans files and may never mix raw scores (RM10 d).
- **Depends on:** [B23](#b23) — search inside one card (`within`) must reach every sub-card and reply under it, and name the path to each hit.
- **Shapes:** [S5](#s5), [U7](#u7)

<a id="b16"></a>
### B16 · Move to project

- **In short:** What is asked: when a card moves to another project (separate files), in what order are the two saves done so a crash leaves exactly one card?
  - Moving a card to another project.
  - With one file per project (B1), there is no single save across both files.
  - The order is the whole question. Rec: make the card in the new project FIRST, then archive the old one.
  - Why that order: a crash in the middle then leaves two cards, never zero. A restart sees the new card's 'moved from' note and finishes the archive.
  - Not proven: nobody has run the crash test.
- **Words used:**
  - *crash-safe*: If the app dies halfway, a restart finishes the job or says loudly what is half done.
  - *archive*: close a card so it no longer shows as open. It is kept, not deleted.
  - *moved-to link*: A link from the old card to the new one, like the code store's 'renamed-to'.
- **Options:**
  - **a** Make it in the new project first, then archive the old card.
    - *Means:* 1. Make the card in the new project, noting where it came from. 2. Archive the old one with a moved-to link. Old links follow to the new card ([F3](#f3)).
    - *Costs:* A crash between the steps leaves two open cards for a moment. A restart finishes the archive, or names the half-done move loudly. Needs a test: kill between steps, restart, exactly one live card.
    - *Opens or blocks:* The card is never lost. Needed only if B1 picks one file per project.
  - **b** Archive the old card first, then make it in the new project.
    - *Means:* 1. Archive the old card. 2. Make the new one.
    - *Costs:* A crash between the steps leaves the card archived and no new card: the work is gone from every board until a restart rebuilds it from the archive. If you had that card open, it also breaks DL-426 (nothing disappears while you have it open).
    - *Opens or blocks:* Never two open cards at once.
  - **c** Object and describe what you want.
    - *Means:* Your words replace the Rec.
    - *Costs:* Depends on your words.
    - *Opens or blocks:* None.
- **Rec: a.** Make the card in the new project first, then archive the old one, joined by a moved-to link, like the code store's 'renamed-to' ([edge.rs](crates/hylla-model/src/edge.rs)).
  - *Why:* with a, a crash leaves at worst two cards, which a restart can see and finish. With b, a crash can leave no live card at all, and one you had open would disappear (DL-426). Each step of a can be safely repeated.
- **Crash-safe order** (two files, no shared transaction: SQLite is atomic per file only, [sqlite.org/lang_attach](https://www.sqlite.org/lang_attach.html); HYLLA §1 crash recovery is universal):
  1. create the card in the new board with a `moved-from` address;
  2. archive the old card with `moved-to`.
  - Each step can safely run twice (idempotent). When the app starts, a moved card whose old copy is not yet archived is finished, or named loudly.
  - Test: kill between steps 1 and 2, restart, check exactly one live card remains.
- **not proven.**
- **Debaters:** earlier draft, Foundation and Person: have it. Path: silent.
- **Missing to decide:** not proven: nobody has run the crash test.
- **Card:** `8b5adad3` (earlier draft's B7).
- **Unblocks:** Wave 2, the one data step: the moved-to link, so moving a card to another project leaves exactly one card.
- **Depends on:** [B10](#b10) — B10's agreed rule: moving a card to another project is yours alone; the move needs that actor rule.
- **Shapes:** [P10](#p10)

<a id="b17"></a>
### B17 · The fold (clash C4)

- **In short:** What is asked: two old rulings clash (board as a fold of events vs a projection of the graph). Record the newer one as the winner and delete the unused fold code?
  - Two old rulings clash.
  - DL-336 item 5: the board is 'a projection of the work graph, never a fold over events'.
  - DL-10, kept by DL-312: 'kanban = pure fold'.
  - The old fold code, Board::fold, is used only by tests and an example.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *fold*: Rebuilding the board by replaying a list of past events, in order.
  - *projection*: Reading the board straight from the stored graph.
  - *superseded*: Replaced by a newer ruling.
- **Ruled:** the board is "a projection of the work graph, never a fold over events" (DL-336 item 5) against "kanban = pure fold" (DL-10, OQ6), which DL-312 keeps as "kanban-as-pure-fold".
- **Code:** `Board::fold` ([board.rs](crates/hylla-workflow/src/board.rs)), used only by tests and an example.
- **Options:**
  - **a** Record that DL-336 item 5 replaces the fold rule; delete the unused fold code (Board::fold) and its example.
    - *Means:* One ruling wins; dead code goes.
    - *Costs:* Small.
    - *Opens or blocks:* None.
  - **b** Keep both rulings and the code.
    - *Means:* The clash stays.
    - *Costs:* Two rulings disagree.
    - *Opens or blocks:* None.
- **Rec: a.** Record DL-336 item 5 as replacing the fold rule, and delete the unused fold code (`Board::fold`) and its example. All three designers agree on this. The orchestrator can rule this; you need not answer.
  - *Why:* DL-336 is the higher number, so it already wins under your log's rule. Nothing real uses Board::fold, and the newer ruling already says the opposite. The orchestrator may rule this (DL-337 item 10).
- **Card:** `d53ad635`.
- **Unblocks:** Wave 2: the unused fold code (`Board::fold`) is deleted in the schema lane.
- **Shapes:** none

<a id="b18"></a>
### B18 · A card linked to a GitHub issue, kept in sync

- **In short:** What is asked: seven small questions about your idea. Each now has a debated Rec; nothing is ruled.
  - Debated 2026-10-06 by ONE agent arguing the three seats (Foundation, Path, Person) in turn, not three separate agents. A three-agent debate is still possible if you want it.
  - Your idea: a setting so a card is made as an "issue": it links to an issue in a GitHub repo you pick.
  - Card and issue share one channel. A change on one side shows on the other: title, Details, comments.
  - Closing: the GitHub issue must REALLY close (a merged PR or pushed commit saying "Fixes #12"). That close closes the card.
  - It is the first link to an outside tracker. Jira and others come later and reuse it.
  - Example: card "Phone paste drops images" ↔ issue `hylla-io/hylla#12`.
    - You comment on the phone → the comment appears on #12.
    - Someone comments on #12 → it appears on the card, with the normal comment alert (DL-546 item 5).
    - A commit "Fixes #12" reaches main on GitHub → #12 closes → the card moves to Done, linked to that commit.
  - Today: nothing of this exists. The board has no link to anything outside Hylla [M].
  - **[M]** = checked in this pass against the cited doc or code. **[I]** = inferred, not checked.
  - The seven questions:
    1. MVP or after?
    2. How does Hylla hear about changes on GitHub?
    3. Which key does it use?
    4. What crosses, and what stays on the board?
    5. What closes the card?
    6. Both sides changed: who wins?
    7. Does a new GitHub issue become a card?
- **Words used:**
  - *issue*: a GitHub to-do or bug report in one repo, numbered, e.g. #12.
  - *sync*: keeping two copies the same; a change on one side is copied to the other.
  - *poll*: Hylla asks GitHub "anything new?" on a timer.
  - *webhook*: GitHub calls a web address when something changes. Your Mac has no public address, so GitHub cannot call it directly.
  - *ETag*: a short tag GitHub sends with an answer. Sent back next time, GitHub answers "nothing changed" (304), and that answer is free.
  - *PAT (fine-grained)*: a personal key you make on GitHub, limited to chosen repos and rights, with an end date.
  - *GitHub App*: a registered app with its own key, installed on repos. Meant for long-running services.
  - *closing keyword*: "Fixes #12", "Closes #12", "Resolves #12" (and their other forms) in a PR or commit message.
  - *default branch*: the repo's main branch on GitHub, usually `main`.
  - *closer*: what GitHub records as having closed an issue: a commit, a pull request, or a project.
  - *mapping*: your declared rule for what matches what, e.g. "the Done column = issue closed".
- **Ruled (what this touches):**
  - Hylla hardcodes nothing: the repo, the fields that cross and the column mapping are your declaration; Hylla enforces it and fails loud (HYLLA §1, DL-402).
  - Keys: settings.db keeps key NAMES only; the value comes from the environment at spawn (DL-164, DL-206). Where keys live is open in [P11](#p11).
  - You can create cards and comment, on desktop and phone, through one composer (DL-540 item 3).
  - One solution per job (DL-546 item 3): GitHub's changes must land through the board's own create, edit, comment and move code, never a second writer.
  - A new comment alerts you like a normal app (DL-546 item 5).
  - Columns: "Waiting on you" first; you reorder and hide them (DL-531). Columns are declared (DL-336 item 4).
  - Linking your identity to Discord, Slack, Jira and teams is after MVP (DL-414 item 3). The nearest ruling; it speaks of identity, not cards.
  - Anything that could carry malware asks "do you trust this source?" first (DL-420). A public repo's issue text is untrusted input; it reaches an agent only fenced (HYLLA §1, Prompts) [I].
- **Code today:**
  - The board has 8 node kinds and 8 link kinds; none points outside Hylla ([lib.rs](crates/hylla-work/src/lib.rs), `WorkNodeKind`, `WorkEdgeKind`) [M].
  - A card edit (`revise`) is compare-and-swap guarded: of two racing edits exactly one lands, the other gets `Drift`. Every older version stays readable (`history`) [M]. A GitHub edit can land as one more version [I].
  - The workspace already has an HTTP client: `reqwest` `=0.13.4` ([Cargo.toml](Cargo.toml)), used by hylla-llm, hylla-mcp and hylla-ingest [M]. So option q3b needs no new dependency [I].
  - A keyword search found no GitHub API client in `crates/` (not proven). The attachment code refuses gh's login file (`hosts.yml`) as an attachment [M].
  - Hylla's own lanes merge on this Mac and push to main without a PR (HYLLA §6, §2.1) [M]. So for Hylla itself the close would come from a commit message, not a PR [I].
- **What GitHub's docs say** (fetched 2026-10-06):
  - Webhooks are preferred over polling. If you poll, use a fixed schedule and conditional requests ([best practices](https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api)) [M].
  - A conditional request answered 304 "does not count against your primary rate limit" (same page) [M].
  - Wait at least one second between write requests; after a limit error, wait a minute, then back off (same page) [M].
  - Limits: 5,000 requests an hour for a PAT or an App install; at most 80 content-creating requests a minute and 500 an hour; at most 100 at once ([rate limits](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api)) [M].
  - One call lists every issue in a repo changed since a time (`since`); pull requests come back as issues too, marked `pull_request` ([issues](https://docs.github.com/en/rest/issues/issues)) [M].
  - That list's `state` defaults to `open` (same page) [M]. A repo-wide poll that forgets `state=all` never sees a close.
  - "Get an issue": 301 if it moved to another repo; 404 if moved or deleted where you cannot read it; 410 if deleted where you can (same page) [M].
  - GitHub cannot refuse a stale edit. "Update an issue" lists no precondition header (same page), and "Conditional requests for unsafe methods, such as POST, PUT, PATCH, and DELETE are not supported unless otherwise noted" ([best practices](https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api)) [M]. The 304 is free only "while correctly authorized with an Authorization header" (same page) [M].
  - One call lists every issue comment in a repo changed since a time; comments can be edited and deleted ([comments](https://docs.github.com/en/rest/issues/comments)) [M].
  - A repo-wide event list exists; a close made by a commit carries its `commit_id`; close reasons are `completed`, `not_planned`, `duplicate`, and `reopened` ([events](https://docs.github.com/en/rest/issues/events)) [M].
  - GraphQL: a close event names its `closer` (a Commit, a PullRequest or a ProjectV2); an issue keeps its edit history (`userContentEdits`) ([GraphQL issues](https://docs.github.com/en/graphql/reference/issues)) [M].
  - Closing keywords work only for a PR into the default branch; elsewhere "merging the PR has no effect on the issues". A commit with the keyword closes the issue when it reaches the default branch, but is not listed as a linked PR. Other repo: `Fixes octo-org/octo-repo#100` ([linking a PR](https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/linking-a-pull-request-to-an-issue)) [M].
  - Webhook relays (smee.io) are for testing: "You should not use smee.io to forward your webhooks in production" ([webhook deliveries](https://docs.github.com/en/webhooks/using-webhooks/handling-webhook-deliveries)) [M]. `gh webhook forward` is for testing only, one person per repo at a time ([gh forward](https://docs.github.com/en/webhooks/testing-and-troubleshooting-webhooks/using-the-github-cli-to-forward-webhooks-for-testing); read from a search summary, not the page) [I].
  - Fine-grained PATs can be limited to chosen repos with Issues read or write; "for long-lived integrations, you should use a GitHub App" ([tokens](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens)) [M].
  - `gh` keeps its login in the system credential store; for headless use and fine-grained PATs it reads `GH_TOKEN` ([gh auth login](https://cli.github.com/manual/gh_auth_login)) [M].
- **How others do it:**
  - Linear's GitHub Issues Sync: title, description, status, labels, assignee and comments sync both ways; a team can also talk privately beside the synced thread ([Linear](https://linear.app/changelog/2023-12-14-github-issues-sync)) [M]. Linear is a hosted service, so it can take webhooks [I].
  - Linear's Jira sync: if Jira refuses an update, "the Linear issue will update but the Jira issue will not"; a Jira status with no match does not move the Linear issue ([Linear Jira](https://linear.app/docs/jira)) [M]. That is a silent split; Hylla would have to say so on the card [I].
  - GitHub for Jira links branches, commits and PRs to a Jira item by its key in their names; it does not sync issues ([Atlassian](https://support.atlassian.com/jira-cloud-administration/docs/integrate-with-github/)) [M].
  - git-bug (issues stored in git) has "bi-directional, incremental" bridges: it pulls issues, comments, labels, title and status changes, and pushes the same back ([git-bug](https://github.com/git-bug/git-bug/blob/master/doc/usage/third-party.md)) [M]. The local-first tool closest to Hylla [I].
- **Options:**
  - **q1a** MVP: build it before release.
    - *Means:* Q1. Linking cards to GitHub issues ships with MVP.
    - *Costs:* A new lane after the board push; no size yet.
    - *Opens or blocks:* Moves a ruled scope: DL-414 item 3 puts outside links after MVP. Only you can do that (DL-348 item 11).
  - **q1b** After MVP; design it now in this box.
    - *Means:* Q1. Talk it through and write the design now; build after the board push (Wave 3).
    - *Costs:* None now.
    - *Opens or blocks:* The board's link design ([F1](#f1)) can leave room for it now, so nothing is rebuilt later.
  - **q2a** Hylla polls GitHub while the app runs, with ETags.
    - *Means:* Q2. On a timer you declare, two calls per linked repo: "issues changed since" and "comments changed since". Unchanged answers are free (304). After the Mac sleeps or restarts, one catch-up call per repo.
    - *Costs:* Changes arrive on the next tick, not at once. Nothing syncs while the Mac is off.
    - *Opens or blocks:* Local-first: no server, no public address. It is what GitHub says to do when you poll.
  - **q2b** Webhooks through a relay (smee.io or `gh webhook forward`).
    - *Means:* Q2. GitHub calls a relay; the relay passes it to your Mac.
    - *Costs:* GitHub says relays are for testing, not production. `gh webhook forward` allows one person per repo at a time [I].
    - *Opens or blocks:* Instant, but leans on a tool GitHub says not to rely on.
  - **q2c** A GitHub App with its own web server.
    - *Means:* Q2. Hylla gets a hosted service that takes webhooks and hands them to your Mac.
    - *Costs:* A server Hylla does not have; your data passes through it.
    - *Opens or blocks:* Breaks local-first. Fits the org server later, not MVP.
  - **q2d** Hylla polls each LINKED issue, not the whole repo, with that issue's ETag.
    - *Means:* Q2, new in the debate. On a timer you declare, one "get issue #12" per linked card, sent with its saved ETag. Quiet issue: 304, free [M]. Changed: read the issue (title, body, state, close reason) and its new comments.
    - *Costs:* One call per linked card per tick, not two per repo. Needs a probe that a new comment changes the issue's ETag [I]; if it does not, add one more conditional call per issue for its comments (still free when quiet).
    - *Opens or blocks:* The cost follows YOUR linked cards, never a busy public repo's traffic. No `since` time, so no clock to get wrong. A close is seen on the same call. Local-first, like q2a.
  - **q3a** Use the `gh` login you already have.
    - *Means:* Q3. Hylla runs `gh api …` as a declared command; the key stays in gh's store and Hylla never sees it.
    - *Costs:* gh's normal login reaches every repo you can reach, not just the linked one [I]. A probe must show `gh api` passes ETags through [I].
    - *Opens or blocks:* Quickest to try. Matches "calling a tool is just a CLI command" (DL-417).
    - A per-project GitHub identity would use `GH_CONFIG_DIR`, the same pattern as `CLAUDE_CONFIG_DIR` ([P12](#p12)).
  - **q3b** A fine-grained key: Issues read and write, only on the repos you link.
    - *Means:* Q3. You make the key on GitHub; settings.db keeps only its NAME (e.g. `GH_TOKEN`); the value comes from your environment or Keychain at start (DL-164, [P11](#p11)).
    - *Costs:* One key to make and renew; it has an end date.
    - *Opens or blocks:* The narrowest key. Fits your "keys only where needed" (P11). No new dependency. Per-project keys follow P11 and [P12](#p12).
  - **q3c** A GitHub App.
    - *Means:* Q3. Register an app; install it on the repos.
    - *Costs:* An app's private key to store, and setup on GitHub.
    - *Opens or blocks:* What GitHub recommends for long-running services; heavy for one person on one Mac.
  - **q4a** Title, Details and your comments cross both ways; board-only things stay.
    - *Means:* Q4. Title ↔ title. Details ↔ issue text. Comments ↔ comments, edits too. Stays on the board: agents' questions and answers, BLOCKED BY, DEPENDS ON, receipts. Attachments do not cross: a link GitHub readers cannot open is noise and leaks the file name; the card says "not sent to GitHub". An `@name` crosses wrapped in code (`` `@name` ``), so a board @ never pings a GitHub user [I: GitHub's rule for code spans not probed].
    - *Costs:* You must see which comments are public. Each crossed comment shows a small GitHub mark.
    - *Opens or blocks:* Like Linear's private talk beside the synced thread. An agent's comment crosses only if your declaration says so, and then its first line names the agent ("agent @name, via Hylla"), because your key posts it as YOUR GitHub account [I].
  - **q4b** Everything on the card crosses.
    - *Means:* Q4. Every comment, agent ones too.
    - *Costs:* Agent chatter lands on a public repo.
    - *Opens or blocks:* Simplest rule; the most noise and the most leak risk.
  - **q4c** Also columns ↔ labels.
    - *Means:* Q4, an add-on to q4a. You declare a label per column, e.g. Running = `in-progress`. Moving the card swaps the label.
    - *Costs:* A label map to keep, per repo.
    - *Opens or blocks:* People on GitHub see where the card is. Off unless you declare it.
  - **q5a** Only GitHub closes the card.
    - *Means:* Q5. Moving a linked card to Done is refused while its issue is open; the refusal names the issue, the way a blocker is named (DL-424). The card closes when GitHub closes the issue. Closed by a PR or commit: Done, with a link to it. Closed by hand, `not_planned` or `duplicate`: the column you declare for that, plus an alert. Reopened: back to the column you declare.
    - *Costs:* A second thing that can refuse a move. It must reuse the blocker's refusal code (DL-546), never a copy.
    - *Opens or blocks:* Your words exactly: the card closes only when GitHub really closes. Hylla never closes the issue itself.
  - **q5b** Only a PR or a commit counts.
    - *Means:* Q5. Like q5a, but a hand close on GitHub does not close the card; the card shows "closed by hand on GitHub" and waits for you.
    - *Costs:* A card can stay open on a closed issue.
    - *Opens or blocks:* Strictest; Hylla cannot stop a hand close on GitHub, only refuse to follow it.
  - **q5c** Either side closes the other.
    - *Means:* Q5. Closing the card closes the issue too (Linear's way).
    - *Costs:* A card closed by mistake closes a public issue.
    - *Opens or blocks:* Against your "GitHub NEEDS to actually be closed".
  - **q6a** The later write wins, quietly.
    - *Means:* Q6. Both sides keep every version, so nothing is lost.
    - *Costs:* You may not notice your edit was replaced.
    - *Opens or blocks:* Silent; against "fail loud".
  - **q6b** The later write wins, and the card says so.
    - *Means:* Q6. A comment on the card shows both versions and which won. Both histories keep the loser.
    - *Costs:* A small notice to build.
    - *Opens or blocks:* Nothing lost, and you are told. Same for a write GitHub refuses: the card is marked "not on GitHub" with the error, never a silent split. "Later" compares GitHub's clock with your Mac's.
  - **q6c** Refuse, and ask you.
    - *Means:* Q6. Neither side changes until you pick. The card gets one normal board question showing both texts (one composer, DL-546); your pick crosses.
    - *Costs:* A question every time both sides edit the title or Details between two polls. With one person and polls minutes apart, that is rare [I].
    - *Opens or blocks:* Safest; fails loud; needs no clock. Comments never clash: they are added, not merged.
  - **q7a** No: only cards you link.
    - *Means:* Q7. Only a card made as an issue, or one you link to an existing issue, syncs.
    - *Costs:* New issues on GitHub do not show on the board.
    - *Opens or blocks:* A busy public repo cannot flood your board.
  - **q7b** Yes, if you turn it on for a repo.
    - *Means:* Q7. Each new issue in that repo becomes a card in the column you declare. Linear does this.
    - *Costs:* Untrusted text arrives on its own; the trust prompt (DL-420) comes first.
    - *Opens or blocks:* The board becomes the one inbox for that repo.
- **Not the debate you asked for.** You asked for "a small research debate team" on this idea. This box was argued by ONE agent in three seats. A real multi-agent debate is owed before your walkthrough.
- **Debaters:** one agent argued all three seats in turn (not three agents). q1: all three q1b. q2: Path brought q2d; Foundation and Person moved from q2a to q2d. q3: Path started on q3a (quickest), moved to q3b; Foundation and Person q3b. q4: all three q4a, narrowed (attachments stay, agent comments off). q5: Path started on q5b, moved to q5a; Foundation and Person q5a. q6: Path started on q6b, moved to q6c; Foundation and Person q6c. q7: all three q7a. Now agreed.
- **Debate findings** (each is how the first version behaves; [I] unless marked):
  - **Echo and loops.** Each link keeps a "last agreed" copy of title and Details, and a pair table: card comment ↔ GitHub comment id.
    - A change crosses only when it differs from the last agreed copy. Hylla's own write comes back equal to it, so nothing crosses again. No hidden marker in the issue text.
    - A polled comment whose id is in the pair table is never imported again.
    - A crash between posting and saving the id would post twice. So the outgoing change is written to the outbox BEFORE the post; on retry, Hylla first looks for a comment by your login with the same text since then, and adopts it.
  - **Both sides edited.** A clash is: both sides differ from the last agreed copy at the same poll. Hylla asks (q6c).
    - GitHub cannot refuse a stale edit [M], so one gap stays: an edit on GitHub in the moment between Hylla's check and its write is overwritten. Hylla re-reads just before writing to make that moment short. GitHub's edit history keeps the lost text (`userContentEdits`) [M]. Stated, not hidden.
  - **Who is the author.** Your key posts everything as your GitHub account.
    - So agent comments do not cross by default; if declared to, each names the agent on its first line.
    - GitHub people show on the card as outside people by their login ([I1](#i1)), never matched to a board @id by name. You declare your own login once; that maps to you.
  - **Questions and answers.** An agent's question, its answer and a wait stay on the board only.
    - A GitHub comment that asks you something arrives as a comment, with the normal alert (DL-546 item 5). Hylla never guesses it is a question.
  - **"Done" with no PR.** Any real close on GitHub moves the card (q5a). A hand close IS really closed on GitHub; refusing to follow it would leave the two sides disagreeing for good, the split Linear shows.
    - Closed by a commit or PR: Done, linked to it. Closed by hand, `not_planned` or `duplicate`: the column you declare (shipped default: Done, marked "closed by hand on GitHub: reason"), plus an alert. Reopened: the column you declare.
    - Moving a linked card to Done while its issue is open is refused through the blocker's refusal code (DL-424, DL-546 item 3).
  - **Privacy.** Sending card text to GitHub is an outward action, so it asks (HYLLA §6).
    - When you link or create, Hylla reads the repo's visibility. Public: "Title, Details and your comments on this card become public on owner/repo" (yes or no) per card. Private: once per repo.
    - The composer on a linked card shows one line, "goes to GitHub (public)", before you send.
    - A repo that turns public: sync stops and the card says so until you say yes again. Visibility is re-read with an ETag, free.
    - Text from a public repo is untrusted: the trust prompt at link time (DL-420), fenced for any agent.
  - **Offline.** Your changes wait in an outbox in work.db; the card shows "2 changes not yet on GitHub". Retried each tick. Asleep or off: nothing moves; on wake, one catch-up pass.
    - The ETags and the outbox are sync bookkeeping, not card history: a small side table in work.db with a UUID per row (DL-321), never a new card version.
  - **Deletion.** Deletes never cross in the first version, either way. Each side marks it.
    - Card deleted: the link ends; the issue is untouched. Today's delete closes the card's thread and refuses only when something outside points INTO it [M], so the card's own link out does not block it.
    - Issue gone (410, or 404 after a move): the card says "issue gone" and keeps everything. Moved (301): Hylla follows, updates the link, and says so.
    - A comment deleted on GitHub: the card's copy is marked "deleted on GitHub" and kept.
    - Issue locked, or any refused write: the card is marked "not on GitHub" with GitHub's error. Never a silent split.
- **First version** (simplest that is still right; all three agree):
  1. One card ↔ one issue, in a repo declared on the project ([P1](#p1)).
  2. Make a new issue from the card, or link an existing one by `owner/repo#12`.
  3. Crosses both ways: title, Details, your comments, new and edited. Nothing else.
  4. Close comes from GitHub only. Hylla never closes, reopens, labels or deletes anything on GitHub.
  5. Each linked issue is polled with its ETag on a declared timer (q2d), while Hylla runs.
  6. A clash asks you (q6c). A refused write marks the card and retries from the outbox.
  7. A fine-grained key on the linked repos only; settings.db keeps its NAME (q3b, [P11](#p11)).
  - Later, each its own talk: labels ↔ columns (q4c), new issues as cards (q7b), agent comments crossing, deletes crossing, Jira.
- **Rec (debated by one agent in three seats): q1b + q2d + q3b + q4a + q5a + q6c + q7a.** Design now and build after the board push. Hylla polls each linked issue with its ETag, no webhooks. A narrow key. Title, Details and your comments cross. Only a real GitHub close closes the card. A clash asks you. Only cards you link sync.
  - *Why:* Each keeps Hylla local-first, the key narrow and nothing silent. q5a is your words: the card closes only when GitHub really closes the issue. Two first thoughts changed in the debate. q2d replaces q2a: cost follows your cards, not the repo, and no clock is involved. q6c replaces q6b: GitHub cannot refuse a stale edit [M], "later" would compare two clocks, and a rare question is cheaper than a quiet overwrite.
- **How it fits the rest of the board** [I]:
  - The link itself: a card → a stand-in for the issue (an anchor), holding `github:owner/repo#12` and the last-seen title and state. That is [F1](#f1)'s Rec and Jira's remote link shape.
  - Where the repo is named: on the project record ([P1](#p1)), as a declared setting with global, per-project and temporary scopes (DL-483).
  - "Make as issue": one switch in the one composer (DL-540 item 3), with the project's default; never a second composer (DL-546).
  - GitHub's people: a GitHub author shows as an outside person, never as you ([I1](#i1)).
  - Columns and close reasons: declared next to the card kinds ([B7](#b7)).
  - Every sync write is one record in the audit log ([U1](#u1)).
  - The daily 07:00 watch ([D1](#d1)) also reads GitHub (last night's CI); it is now a scheduled GitHub workflow (card 924816fc). One GitHub reader for both, not two (DL-546).
  - For Hylla itself: a GDD merge or a lane landing on main could put "Fixes #12" in the commit for a linked card. The issue closes when that commit is pushed, and the card follows (q5a).
  - Jira later: the same declaration (tracker, project, field map, column map, close rule) with a Jira reader. Jira also needs webhooks or polling; same choice as Q2.
- **Missing to decide:**
  - Nobody has run any of it. Probes owed before a build: a new comment changes the issue's ETag (else q2d adds a comments call); a code-wrapped `@name` pings no one; posts made with a fine-grained key show your account as author.
  - Designed in the debate, not built or tried: the echo rule, the outbox and where the ETags live (Debate findings above).
  - Answered: GitHub cannot refuse a stale edit [M]. That is why the Rec moved to q6c.
  - Not decided: the shipped default timer; whether sync also runs while only Hylla's MCP server is up (not the app).
  - No size for any option.
- **Your answer so far:** your words, 2026-10-06: "a config option, for card items to be created as "issues" and then have them link a gh repo issues and both card and gh issue gets kept in sync … but gh NEEDS to actually be closed, like if it is connected to a pr for the hylla board card to close. it starts the "connect" to other things in board like jira, but gh is the most logical and easiest start... it requires planning and discussion".
- **Card:** none (new; your idea in chat, 2026-10-06).
- **Unblocks:** No build wave yet: a written design for linking a card to a GitHub issue, the first outside tracker; Jira later reuses it.
- **Depends on:** [B10](#b10) — q5a adds a second gate that can refuse a move (the issue is still open); B10's case rests on one link kind holding a card back.
- **Depends on:** [D1](#d1) — the 07:00 watch opens GitHub issues that a session turns into cards, a hand-made version of this sync; one GitHub reader could serve both [inferred].
- **Depends on:** [K5](#k5) — card text synced to GitHub leaves through valv, so personal data is redacted by default (DL-624 item 5).
- **Depends on:** DL-622 item 1, DL-624 item 2 — valv is the only key holder and a call using a held secret passes through it; recheck q3b (env or Keychain) and q3a (gh's own credential store) against that.
- **Shapes:** none

<a id="b19"></a>
### B19 · Mark up any file from a card, and comment on a part (DL-571, DL-577)

- **In short:** find and prove the smallest flow that meets the ruled viewer and markup requirements: open card files in Hylla's phone viewer, swipe between them, choose Mark up to use Apple's tools on a copy, and send the linked copy. Commenting on a part of the card, a comment or an attachment remains required.
  - Ruled (DL-577): the platform's own markup tools on a **copy**. The copy goes to the card's attachments, linked to the comment and through it to the original. No Hylla ink layer, no byte-for-byte compare.
  - Every file kind: images; PDFs and ebooks (treated as images); word documents; code and text.
    - EPUB ingest is ruled MVP, through a zip-reading crate (DL-623 item 1). The crate and its pin are a separate approval (DL-382).
  - For MVP every edit from a card is a copy, named `<name>-markup`; agents use it to make the change.
  - Example: you open a screenshot from a card, circle the clipped title with the iOS marker, write "cut off here", and send it to the builder. The marked copy sits on your comment, linked to the original screenshot.
  - Why now: today you can only pick an option or describe a fix in words. A marked copy says it at once.
  - If left alone: DL-571 and DL-577 are unmet at release.
- **Words used:**
  - *copy*: a new file holding your marked-up or edited version; the original is never changed from a card (MVP).
  - *native tools*: the device's own markup (on iOS the marker, pen, text and shapes).
  - *tillsyn*: full oversight. Hylla is lagom plus tillsyn: from a card you mark up and explain; the agent does the editing.
- **Q:** What is the smallest flow, on phone, iPad and Mac, from "open the file" to "marked copy sent on a comment, linked to the original"?
- **Ruled:** DL-577 (native tools on a linked copy; all file kinds; copies only for MVP; direct editing of code and documents from a card after MVP, once language-server and formatter support is there). DL-571 items 2-5 (a comment can anchor to a passage of a card's text; the same machinery serves applets; labelled recommendations; lagom). DL-575 (a file opens full screen, zooms, closes by Back, X or swipe).
- **Manual fallback, not acceptance:** mark up in iOS Photos or Mac Preview and attach the result with **Add file**. This does not meet the required in-app viewer and Mark up flow.
- **Superseded:** the live-ink design (`.hylla/evidence/2026-10-07-markup/DESIGN.md`) and its 10 calls. Kept only as a record of what was considered.
- **Ruled since:** DL-585's markup flow, amended by DL-662/664. On phone, every card file opens in Hylla's own full-screen viewer, including PNG, JPEG, HEIC/HEIF and PDF. Swipe between files in card order; back from the first returns to the card where the person was. A zoomed file pans first; only at its edge may a swipe change file. Back swipe works wherever there is a phone back arrow. A **Mark up** button opens Apple's markup; saving stays per DL-585. Its item 8 (Done or swipe closes) applies only inside markup, not the card viewer. These are requirements; probes and real-device proof remain owed.
- **Your answer so far:** your words, 2026-10-07: "open an image FULL screen, have native iOS tools to allow editing … user marks it up, it goes to the folder … if it needs to be a copy, actually definitely should be a copy!!! And hylla links that copy to the comment and links it to the original from the card … This idea applies to more than images, it is code, word docs, images … mvp, all edits are just a copy and the agents use that to fix it … soon after mvp for code or docs … maybe we will allow actual editing of the file from the card … Hylla is more 'Tillsyn' 'oversight'."
- **Proof owed:** native markup reached from the Tauri app, marked-copy saving, Hylla-viewer swipes and first-file back, including zoom/pan boundaries (DL-585/662/664). Recheck implementation state; this plan does not prove whether card-text editing or markup already shipped.
- **Card:** the board card "Q: Marking up images and text (DL-571)".
- **Unblocks:** the markup lane; the applet markup tools; comments on any part of a card.
- **Depends on:** [A5](#a5) — A5 part 3 narrows the asset protocol; files opened from a card full screen load through it (MediaView's convertFileSrc).
- **Shapes:** [A6](#a6)

<a id="b20"></a>
### B20 · Watch cards, columns and the board

- **In short:** notifications follow your subscriptions, plus items addressed to you (DL-633). The built-in default watches only **Waiting on you**, not the whole board. You can change it at any time, like column names and behaviour.
- **Watch controls:** a card or column has a Watch toggle, usable while editing or commenting, or afterwards. Notifications settings list every watch, including board-wide watches.
  - Manual watches are the default. “Watch what I create or comment on” is an option, off by default, built alongside them.
  - Each watch chooses anyone, people or agents; default anyone.
  - Event kinds are editable starting defaults, not a fixed taxonomy: widen or narrow them.
  - Every entry carries a declared type from an open registry (DL-634). Defaults exclude routine **status** entries; users can include them. The recipient's watch and type choices decide. Sender-side silence is retired; an agent cannot defeat a selected subscription.
- **Recipients:** explicitly addressed items arrive independently of watches, using the structured recipient field, never body text (DL-636). A “needs you” column has a configurable recipient, the developer for now.
  - Agents manage only their own watches, never Drafts or private columns; their watches end with the session.
  - Nothing changes a person's watches or settings without a prompt they approve. Agents' own watch changes need no user prompt.
- **Devices:** each device chooses its event kinds. Snooze for a chosen duration or a repeating schedule. Group pushes per card over the user's declared window, showing the count.
- **Setup and prototype walkthrough:** show the Waiting-on-you default and offer **Keep defaults** or **Customize**. Walk through a card watch, a column watch, event types (including status), sender filters, per-device preferences, snooze and the off-by-default auto-watch option. Show the approval before a user-setting change, not after.
  - The prototype must present these choices as requirements, not suggest they already work. Refresh its baked planning graph from this source before the live walkthrough.
  - Prerelease acceptance uses real desktop and phone delivery: a subscribed event arrives; an unselected status event does not; a sender cannot defeat the chosen subscription; explicitly addressed items arrive and body text alone never routes; agent watches cannot expose private columns; denied setting changes leave settings unchanged; grouping shows the declared count and snooze resumes as configured. Read screenshots and run accessibility and careless-use checks.
  - Phone pushes show the card title, author and first line, encrypted end to end and decrypted on the paired phone (DL-634). Apple must not be able to read that text. Fixed words remain until the encrypted path lands; verify the actual build, never infer working previews from the ruling.
- **Receipts and reminders — joint discussion:** a viewer must not see their own delivery or read status. Receipt changes never send a notification or wake an agent on their own. An agent needs a small receipt lookup for a specific original item, without reading its whole card.
  - An explicit **Remind** action resurfaces the original card or comment for its recipient. It neither resends the text nor adds a comment. People need the same action with each other.
  - **Open:** whether and how people may disable receipts to other people, subject to project-owner rules. Do not choose a settings or enforcement scheme without that discussion.
  - **Prototype:** show a recipient viewing an item with their own status hidden; another sender checking that item's receipt; an explicit reminder opening the original item; and the unresolved receipt-privacy choice. Keep receipt state distinct from an answer.
  - **Acceptance to prove:** desktop and phone hide the viewer's own status; receipt writes cause no independent pushes or agent events; the small lookup returns the intended item's state; reminding creates no duplicate item or comment. Check repeat reminders, reconnects and unanswered versus answered items. These are requirements, not a claim that a receipt API or reminder control exists.
  - **Discussion card:** `f34fccbb` — “DISCUSS (you + planner): read receipts…”. Recipient routing follows the structured-field ruling (DL-636); the concrete design is reviewed on card `7c063522`.
- **Rests on:** DL-633 and DL-634; DL-582's typed thread entries; the board view ([B11](#b11)). These are requirements, not shipped-state claims.
- **Unblocks:** user-controlled subscriptions and an understandable setup walkthrough
- **Depends on:** [B7](#b7) — declared entry types and alert headings give watches meaningful filters and notices.
- **Depends on:** [B11](#b11) — card and column Watch controls belong in the board view.
- **Depends on:** [I4](#i4) — delivery receipts must distinguish a new event from re-delivery of an answered question.
- **Depends on:** [K5](#k5) — a valv warning must carry a declared notice type for the same recipient controls.
- **Depends on:** [B23](#b23) — nested replies need explicit recipients and event identity, without bypassing watches.
- **Shapes:** [S3](#s3)

<a id="b21"></a>
### B21 · Communication cards vs execution cards (DL-584)

- **In short:** your ruling DL-584, to plan together. Hylla's defaults, docs, tutorial and the orchestrator prompts a user allows should turn a stream of thought into logical cards (history kept, each piece with its author and id).
  - They ask the user, on a separate notifying card, whether the split is right.
  - They never let an agent execute from a card that mixes concerns.
- **Ruled:** DL-584 (how Hylla offers this to users is planned in this file and the prototype, item 5).
- **Rests on:** DL-582 (entry kinds, labels, notify); the board view ([B11](#b11)).
- **Unblocks:** Hylla's shipped defaults and tutorial for splitting a stream of thought into cards
- **Depends on:** [B11](#b11) — this box rests on the board view (B11).
- **Depends on:** [I1](#i1) — each piece is kept with its author and id (DL-584 item 2): I1's author model.
- **Depends on:** [B7](#b7) — communication versus execution cards (DL-584) is a split by card kind, beside the Q:/N:/C: prefixes.
- **Shapes:** none

<a id="b22"></a>
### B22 · A "Waiting for agent" column

- **In short:** your idea (board talk, 2026-10-07): a "Waiting for agent" (or "Queued") column.
  - When you answer a card in Waiting on you, it moves there by itself and goes to the right agent.
  - If that agent ends, keep its addressed item and history, mark the recipient ended, and tell the sender (DL-636). No new holder of the name inherits it automatically.
  - Reassign, start or restart only when declared permissions allow; otherwise escalate to the declared agent or person. Dependent work stays blocked across restart until the declared resolution, not merely a move to Backlog or Done.
  - Until the board is planned, the orchestrator moves answered cards by hand (DL-561).
- **Rests on:** the board view ([B11](#b11)); the board control rulings (DL-574); columns are yours (DL-568).
- **Unblocks:** answered cards that reach an agent without the orchestrator moving them
- **Depends on:** [I4](#i4) — distinguish a new send to an ended recipient (refuse, keep text) from an existing pending item (retain, block and recover or escalate under DL-636). A restart keeps the id (DL-535 item 1); a new agent with the same name does not.
- **Depends on:** [B11](#b11) — this box rests on the board view (B11).
- **Depends on:** [I8](#i8) — the 'right agent' is the one that asked, which works once each orchestrator asks under its own id.
- **Shapes:** none

<a id="b23"></a>
### B23 · Nesting: sub-cards, replies on replies, and how strict

- **In short:** Cards have sub-cards and comments have replies to any depth; a question is a marked comment closed by its answering reply (DL-642). Sub-cards show inside their parent by default, with a child-status bubble; separate board cards are an optional view. Moving a parent never moves its children. The narrower rule wins; agents only tighten, and loosening needs the person's approval (DL-665). Activity lifting and field storage remain separate planning choices.
  - Your idea (TALK card f2edb062): "everything nests"; "a bit of a nested mess, but the container stays the same"; as strict as you want "depending on project, level, space, or applet".
  - Your words since: "why is there a card and a question… we just want the card and the comments."
  - What you see is the same in every storage option: a Sub-cards fold, Reply on every comment, Search this card, Move under…, and a parent chip on the board.
  - The storage options differ only in what is stored, what it costs and what breaks.
  - Today: sub-cards already nest at any depth, but the app never shows them. A comment can hang only on a card, so a reply to a comment is not possible.
  - Example: card "Ship sharing" › sub-card "Phone link" › comment "fails on wifi switch" › reply "seen it too" › reply "fixed".
  - Columns, hiding and drag are B11's (DL-531). They are in progress on lane work/boardui.
- **Words used:**
  - *container*: the top card. It sits in a column; everything inside it belongs to it.
  - *sub-card*: a card filed under another card (`child_of`). It is a full card, with its own column and thread.
  - *entry*: one piece of a card's thread: a comment, question, answer or outcome (DL-582).
  - *reply*: an entry that hangs on another entry instead of on the card.
  - *needs-you label*: a mark on a comment that makes it a question for you. A reply to it closes it.
  - *re-parent*: give a card a new parent. *re-hang*: move an entry to another card or entry, keeping its author and id (DL-584 item 2).
  - *rule*: a limit you declare in Settings, e.g. "at most 2 levels of sub-cards here".
  - *scope*: where a rule applies: everywhere, a card kind, a depth; later a project, space, applet or level.
  - *Designers*: four planning agents, one per storage option, then a skeptic that checked them against the code, then a judge (2026-10-12).
- **Ruled:** two links never do one job (DL-467); a wait is never the up/down axis (DL-469); the card is the container, the thread holds the flow, and an agent never works from a mixed card (DL-584 items 1-3); no nested-box look (DL-534 item 4, DL-521 item 11); every entry carries its kind, label and notify flag (DL-582); new activity moves a card to the top (DL-616, DL-619 item 2); you declare policy, Hylla owns how the graph is built (DL-402); a data change is proven on a copy of your data, run once, then deleted (DL-601).
- **Ruled since:** an open question or unsent draft is never folded when a card opens (DL-625 item 2). An agent can search within one card, MVP ([B15](#b15); your words on the TALK card, DL pending).
- **Linking requirements (DL-644/650/655; card `5055f69e`):** `[[` opens the picker; selected links use structured `links` and `refers_to` edges, never body-text parsing. Open the exact card, comment or pinned file lines; Mac Space previews, and the phone opens full screen. Access checks still apply. Linking, recipient membership ([I4](#i4)) and execution prerequisites stay separate.
  - Nesting schema and local-cache versus server resolution remain technical design choices. Files may load lazily; that must not replace DL-635's default local board copy. No storage mechanism is approved here.
- **Code:**
  - `admits` ([lib.rs](crates/hylla-work/src/lib.rs)): `on` joins a comment, question or outcome to a card only; `child_of` joins a card to a card.
  - `insert_card`: a parent must be a board card with a column, and no depth limit is set there, so sub-cards already nest at any depth. Not proven: that no other depth limit exists in the crate.
  - `answer_addressed` refuses when the card an entry hangs on has no column; `retire_card` (delete) collects only the entries hanging straight on the card. Both must learn about replies.
  - A question is its own stored node today, beside the card (its id starts `hylla.work@main/question/`; seen through the board MCP on card 2042d042).
  - Board search embeds "each piece its own embedded unit" and names the node that matched (`MatchReason.node`); it has no filter for one card ([search.rs](crates/hylla-work/src/search.rs)).
- **Options:**
  - **Label-only** Cards and comments only; a question is a comment with a "needs you" label. → changes [B8](#b8)
    - *Means:* One card, its comments and their replies. A question for you is a comment marked "needs you". Your answer is a reply to it, and that reply closes it. Sub-cards keep a real column, as today. The `on` link may also join a comment to a comment, so replies nest.
    - *Costs:* One Rust lane, then one front-end lane. The board events agents read (question, answer, follow_up) change a little. Today's questions move over once: a data step, proven on a copy of your work.db, run once, then deleted (DL-601). About 30 files name the entry kinds (the skeptic's count, not re-checked).
    - *Opens or blocks:* Ends the "text shown twice" bug for good, because no separate question sits behind the card. B8's "an answer closes a question" becomes "a reply closes a needs-you comment".
  - **Keep-kinds** Keep today's kinds (card, comment, question, answer) and links, and let them nest.
    - *Means:* Cards stay cards and entries stay entries. The `on` link may also join an entry to an entry, so replies nest. The separate question stays hidden behind the card, so you never see it twice. The container is found by walking up the links, never stored a second time.
    - *Costs:* The smallest: one Rust lane, then one front-end lane. About 66 lines in 14 files name the `on` link (one designer's count, not re-checked). Your stored cards should not change; not proven until a copy of your work.db is opened with the new code.
    - *Opens or blocks:* It keeps the extra question object you asked to drop. A comment never turns into a card in place: a new card is made, and the comment re-hangs under it with its author and id (DL-584 item 2).
  - **One-type** One stored type for cards, comments, questions, answers and outcomes; the kind becomes a label you declare. → changes [B3](#b3), [B8](#b8)
    - *Means:* One shape to write, read and search; a new kind is just a settings row.
    - *Costs:* The largest. The kind is part of every node id, so every id changes, and card keys, orders, receipts and outside links must all be remapped. Its proposed indexes go into the storage table code that the code graph (hylla.db) shares.
    - *Opens or blocks:* Questions and answers become a declared role on an item. It changes B3's capacity group (a parent card held through `child_of`).
  - **Narrowest** When two of your rules disagree, the rule for the narrowest place wins.
    - *Means:* A loose applet can sit inside a strict project. An agent may only add a stricter rule; a looser one needs your yes, as column changes do (DL-597).
    - *Costs:* The Rules screen must show which rule won, and why.
    - *Opens or blocks:* Matches your "as strict as the user wants depending on project, level, space, or applet".
  - **Only-tighten** A narrower place can only be stricter than the place above it.
    - *Means:* Your rules merge the way lagom does: narrow only.
    - *Costs:* The simplest to reason about.
    - *Opens or blocks:* No loose applet inside a strict project.
  - **Own-tile** A sub-card shows on the board as its own card, with a chip naming its parent.
    - *Means:* You can drag it to its own column; that column is its status. The parent shows "3 sub-cards · 1 done".
    - *Costs:* More cards on the board. A filter to hide sub-cards comes with card filters, after MVP.
    - *Opens or blocks:* A sub-card that waits on you shows in Waiting on you (DL-561).
  - **Inside-only** Sub-cards show only inside their parent.
    - *Means:* The board shows top cards only; a sub-card's status lives inside its parent.
    - *Costs:* A sub-card that waits on you must surface through its parent.
    - *Opens or blocks:* A cleaner board, but a sub-card's column changes are hidden.
  - **Lift-above** Activity anywhere inside lifts that card and every card above it to the top.
    - *Means:* A busy sub-card never leaves its parent buried. You see where things move (DL-616, DL-619).
    - *Costs:* Activity deep inside reorders more cards.
    - *Opens or blocks:* Extends DL-619 item 2 to nesting.
  - **Lift-own** Activity lifts only the card it happens on.
    - *Means:* A reply deep in a thread lifts the card whose thread it is.
    - *Costs:* A parent can sit low while its sub-cards are busy.
    - *Opens or blocks:* DL-619 item 2 as written.
  - **Flex-fields** Board details stay in flexible fields (JSON), not indexed columns.
    - *Means:* The rule "a field we filter on must be an indexed column" (DL-498 item 4) stays for artifact rows only.
    - *Costs:* Needs a DL that says so. Reading DL-498 item 4 as "ingest rows only" is an inference from its text ("Rows: the slot anchor…").
    - *Opens or blocks:* The board stays flexible. Search still works on everything.
  - **Indexed** Board fields get indexed columns too.
    - *Means:* Every board field used to filter becomes its own column.
    - *Costs:* A schema change for each new field, each with its data step.
    - *Opens or blocks:* Faster filters; a less flexible board.
- **Debaters:** Designers: four agents each argued one storage option: Keep-kinds, one nesting link, One-type, and a question as a flag on a card or entry. The skeptic showed that a sub-card with no column would hit the run-card check on nine code paths, and kept real columns. The judge picked Keep-kinds as the cheapest. Your words ("we just want the card and the comments") move the Rec to Label-only, the flag design in your form. The one-nesting-link option is dropped: it merges child work and a remark, which mean different things.
- **Implementation direction:** follow DL-642 and DL-665: marked comments for questions, narrower rules, nested-by-default sub-cards with status summaries, and an optional separate-cards view. The options above explain tradeoffs, not unanswered votes on settled requirements. Lift-above and Flex-fields remain recommendations only; neither is approved by the nesting ruling.
  - *Why:* Marked comments avoid a duplicate question object. Nested-by-default presentation keeps the board readable; optional separate cards expose independent child status without changing identity. The status bubble preserves child-column visibility. Activity lifting is a separate choice, not a consequence of moving a parent.
  - Rust lane 1: replies (`on` from a comment to a comment); the needs-you label and the reply that closes it; today's questions moved over once, on a copy first (DL-601); every walk climbs to the container (answer, follow-up, delete, archive, the board channel, building the thread, search); re-parent a card (loops refused) and re-hang an entry, each writing a board-change line; `reply_to` on comment; `within` (the card and everything under it) plus a path on each search hit; a card read returns its tree, drained page by page, any limit reported; a work.db shape version (DL-595 item 6).
  - Front-end lane after it: the Sub-cards fold, the reply line, "Continue thread" past 3 indents on a phone (never hiding an open question, DL-625 item 2), the parent chip, the breadcrumb, Move under…, and Search this card. An entropy agent runs (DL-576).
  - Rust lane 2, the rules: a settings.db table; the shipped default is one loose row you can edit; it is read fresh on every write; a rule Hylla cannot read refuses every write it covers, naming the rule; scopes today are everywhere, card kind and depth; a project, space, applet or level scope is refused loudly until P1, P6, A1 or L1 gives it something to attach to.
  - Re-parenting stays inside a level (B10's agreed rule); under your L1 answer a, that means one branch.
- **Ruled design (DL-642, DL-665):** cards and comments nest to any depth; a question is a marked comment, closed by its answering reply. Sub-cards show inside their parent by default; the parent's status bubble counts children by column. The person may turn on a separate-cards view with parent chips. FE and MCP attach/detach preserve child identity. Each child keeps its own column when its parent moves. The narrower rule wins, with loud, clear conflict errors; agents may only tighten and loosening needs the person's approval. These are requirements, not shipped evidence.
- **Still open:** Lift-above versus Lift-own, and Flex-fields versus Indexed, are not decided by DL-665. Flex-fields needs an explicit ruling on DL-498 item 4; no storage or activity-lifting choice is inferred from the nesting answer.
- **Tillsyn:** Go Tillsyn nested cards with no depth limit, but comments never nested. Its nesting rules froze when a project was created, and a broken rule file let anything through. This design keeps nesting, adds replies, and keeps rules live and loud. It is stated on its own terms; clash C3 stays with [L1](#l1).
- **Your answer so far:** "we NEED the tillsyn style 'nesting', everything nests … comments get direct comments, sub cards get direct comments and those can get sub comments … the container stays the same … hylla NEEDS to be able to be as strict as the user wants depending on project, level, space, or applet" (TALK card f2edb062). Then: "why is there a card and a question… we just want the card and the comments" (quoted on card 2042d042).
- **Missing to decide:**
  - Not proven: Label-only's move of today's questions. Nobody has run it on a copy of your work.db.
  - Not proven: Keep-kinds needs no data change.
  - The line and file counts above come from the designers' searches and were not re-checked.
  - Not checked: whether lane work/boardui covers column colour and remove.
  - Whether a parent can finish while a child is open stays in [B10](#b10), question 1.
  - Who a reply notifies: [B20](#b20).
- **Card:** 2042d042 ("Q: Nesting: sub-cards, replies on replies, how strict"); f2edb062 (TALK). Related, in Backlog: "DESIGN: projects, spaces, boards and nested scoped access (tillsyn study + proposal)" (c31ba9cc) and "Board per project and sub-project, nested (Tillsyn-style, better)" (87d7a79f).
- **Unblocks:** Wave 3, Rust lane: sub-cards shown at any depth, replies on any comment, the needs-you label, Move under…, search inside a card; then the front-end lane; the rules lane after it.
- **Shapes:** [B3](#b3), [B8](#b8), [B10](#b10), [B11](#b11), [B15](#b15), [B20](#b20)

---

<a id="naming"></a>
## Naming the depends-on edge

- **In short:** What is asked: which word replaces DEPENDS ON for the card-to-real-thing link: relies on (Rec), uses, draws on, or another?
  - Pick the word for the link from a card to a real thing it needs: a function, a file, a database, some papers.
  - You asked: "maybe we change the wording for depends on so it is more clear?" The choice is yours (DL-467 item 2).
  - It must never read as a wait. BLOCKED BY is the wait ('wait until X is done').
  - Why not keep 'depends on': Hylla's code already uses that word for code links, lock-file links and every board link, and YouTrack uses it to mean order.
  - Test sentence: 'card X ___ function Y'.
  - This is the same question as B5; answer it once, here. Your choice sets the word for B5.
  - Options 1-6 are the six best words. Option 7 is your own word, or one ranked lower in the table: choose 7, then write the word in the comment field under this box.
  - Not offered: 'needs', because 'needs Y first' is a wait.
- **Words used:**
  - *stored verb*: the word saved in the database for this link.
  - *MCP tool name*: the name agents call, e.g. hylla_card_rely_on.
  - *YouTrack*: an issue tracker; it uses 'depends on' to mean order.
  - *W3C PROV-O*: a web standard for where things came from; its word is 'used'.

**What the edge is.** It runs from a board item to a real thing outside the board: a code node (ideally a function or block, which may come from a library), a file, or a resource such as an ingested database, a set of papers or research. It never points at a board item, and it never means order. "Blocked by" is the only board-to-board edge (DL-467 items 1–3).

**The contrast (DL-469 item 1).** BLOCKED BY is a WAIT: "this cannot happen until X is done", and most waits could be shifted. This edge is REAL RELIANCE: the item literally needs a real thing that exists. A wait may sit beside it but never stands in for it. You asked for the names again in that light; the ranking below is redone for it.

**The developer's words:** "depends on is more a resource type thing... maybe we change the wording for depends on so it is more clear? what do we change it to? put many suggestions in that file!" (`.hylla/evidence/2026-10-02-planning/corrections-after-launch.md`).

**The choice is yours** (DL-467 item 2: "naming options are owed to the developer"). Verdicts below are advice, not rejections.

**Why "depends on" has to go.** The name already means other things:
- **Inside Hylla's corpus graph:** `EdgeFamily::DependsOn` stores the token `"depends_on"` (`crates/hylla-model/src/edge.rs`, `EdgeFamily::as_str`).
- **Lock-file edges:** the lock-file edge kind is also `"depends_on"` (`crates/hylla-deps/src/nav.rs`, `DEPENDS_ON_KIND`).
- **Every board edge today:** every work edge is stored under that same family (`crates/hylla-work/src/lib.rs`, `edge_family: EdgeFamily::DependsOn`).
- **In issue trackers it means order:** YouTrack's default Depend link is "depends on" / "is required for", and "must be resolved before another issue" (https://www.jetbrains.com/help/youtrack/server/link-types.html). Jira teams add a custom "depends on" that duplicates "blocks" (secondary source: https://ones.com/blog/jira-linked-issues-options-when-to-use-each-link-type/). So the word itself invites the BLOCKED BY reading.

### What a name must pass

1. A dyslexic reader understands it at once.
2. It reads correctly as "card X ___ function Y" and as a short edge label.
3. It cannot be mistaken for "blocked by", which is a wait (DL-469): it says reliance, never waiting.
4. It fits code, files and papers.
5. It is short.
6. It works as a verb in an MCP tool name.
7. It does not clash with a tracker's link names, or with a token Hylla already uses.

### What the trackers use (checked 2026-10-02)

| Tracker | Link names | Source |
| --- | --- | --- |
| Linear | blocked, blocking, related, duplicate | https://linear.app/docs/issue-relations |
| Jira | relates to · duplicates / is duplicated by · blocks / is blocked by · clones / is cloned by · remote links default to "links to" | https://confluence.atlassian.com/adminjiraserver/configuring-issue-linking-938847862.html · https://developer.atlassian.com/server/jira/platform/using-fields-in-remote-issue-links/ |
| GitHub | blocked by, blocking | https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/creating-issue-dependencies |
| YouTrack | depends on / is required for · relates to · duplicate · subtask | https://www.jetbrains.com/help/youtrack/cloud/link-types.html |
| Azure DevOps | Affects / Affected by (CMMI only) · References / Referenced by · Successor / Predecessor · Related · Parent / Child · Tested by / Tests · Consumes From / Produces For | https://learn.microsoft.com/en-us/azure/devops/boards/queries/link-type-reference |

None of the five uses: relies on, uses, draws on, works with, builds on, consults, touches, grounded in, calls on, informed by.
The YouTrack and Jira lists partly come from search summaries and a vendor blog; the Azure, Linear and GitHub pages were fetched directly.

### Hylla tokens already taken

String literals searched across `crates/**/*.rs` with `rg`.

- **Already in use:** `references`, `cites`, `concern`, `source`, `input`, `depends_on`, `calls`.
  - `references` and `calls` are in `DEPENDENCY_VERBS` (`edge.rs`), the verbs that order summaries.
  - `cites` is a named corpus DependsOn verb (`edge.rs` docs). DL-337 item 3 rules a producer for it; none is built yet (keyword search).
  - `concern` is a corpus retraction verb (`crates/hylla-storage-sqlite/src/apply.rs`, the list of allowed edge pairs).
  - `file.Source` is a node kind (`crates/hylla-model/src/node.rs`, `SOURCE_FILE_KIND`).
- **Board edge with a near name:** `refers_to`, documented as "context a writer pointed at, never a dependency" (`WorkEdgeKind::RefersTo`, `crates/hylla-work/src/lib.rs`).
- **Absent as tokens:** uses, draws_on, works_with, builds_on, consults, touches, grounded_in, relies_on, needs, targets, affects, reads, consumes, related.
- **`requires`** appears only once, as an error-text check in `crates/hylla-mcp/src/authority_gate.rs`. It is not an edge token.

### Ranked options

Best first. Each reason is checked against the tests above, with the DL-469 contrast: blocked by = a wait; this edge = real reliance on a real thing. Verdict: **Good** · **Fair** · **Weak** · **Poor fit**.

| # | Name | Reads as / label / MCP | Verdict | One-line reason |
| --- | --- | --- | --- | --- |
| 1 | **relies on** (also: rests on, leans on) | card X relies on fn Y · `relies_on` · `hylla_card_rely_on` | Good | Says exactly what the edge is: real reliance on a real thing, the opposite of a wait. Fits code, files, data and papers; no tracker or Hylla token clash. Risk: close to "depends on", so the docs must say blocked by is the wait. |
| 2 | **uses** | card X uses `parse_x` · `uses` · `hylla_card_use` | Good | Shortest plain verb; fits code, files, data and papers; no tracker or Hylla token clash; matches W3C PROV-O `prov:used` (an Activity uses an Entity, https://www.w3.org/TR/prov-o/). Says less than "relies on": a card can use a thing it could do without. |
| 3 | **draws on** | card X draws on papers P · `draws_on` · `hylla_card_draw_on` | Good | Clearly a resource, never an order; very good for papers and research. A little odd for a function, and two words. |
| 4 | **works with** | card X works with the sales DB · `works_with` | Good | One of your own starters; neutral across code and papers; "with" never reads as "after". Vague, and sounds two-way. |
| 5 | **builds on** | card X builds on library fn Y · `builds_on` | Good | Plain; good for extending code or research. "Build" can suggest a compile step, and it is wrong for a paper you only review. |
| 6 | **consults** | card X consults papers P | Fair | Clear resource sense for research and databases. Implies read-only, and is weaker for code you will change. |
| 7 | **consumes** | card X consumes the sales DB · `consumes` | Fair | Azure's "Consumes From" is a resource link, not order. Sounds like using something up; odd for papers. |
| 8 | **touches** | card X touches fn Y · `touches` | Fair | One short word, and DL-466 item 7 already says "files and nodes it touches". Implies change, so it is odd for papers and overlaps [B6](#b6) "plans". |
| 9 | **grounded in** | card X grounded in papers P | Fair | Hylla's own word (HYLLA.md §1, "grounded context"). Abstract, weak as a tool verb, and "grounded" already means summary grounding. |
| 10 | **calls on** | card X calls on fn Y | Fair | Reads well for code and people. Close to the corpus verb `calls` (`DEPENDENCY_VERBS`). |
| 11 | **reads** | card X reads papers P | Fair | Very plain. Read-only, so wrong for code the card changes; clashes with read tools (`hylla_gdd_read`) and audit read records. |
| 12 | **informed by** | card X informed by research R | Fair | Fits research. Passive, two words, and a poor tool verb. |
| 13 | **targets** | card X targets fn Y | Weak | Good for code being changed, wrong for papers; this file already uses "targets" for what the edge may point at ([B4](#b4)). |
| 14 | **links to / points to** | card X links to fn Y | Weak | Too generic: every edge links (Jira's default remote-link word). Overlaps `refers_to`, which the code's doc comment says is never a dependency (`WorkEdgeKind::RefersTo`, not a ruling). |
| 15 | **requires** | card X requires file F | Weak | YouTrack's ordering link is "is required for"; it can read as a wait. |
| 16 | **cites** | card X cites paper P | Poor fit | A named corpus verb (`edge.rs`); odd for code. |
| 17 | **references** | card X references fn Y | Poor fit | Already a corpus dependency verb in `DEPENDENCY_VERBS`; also near the board's `refers_to` and Azure's "References". |
| 18 | **related** | card X related to fn Y | Poor fit | Linear and Azure use it for the vague link with no order and no reliance. |
| 19 | **input / source / resource** (nouns) | card X — resource → DB D | Poor fit as the edge name | Nouns, so "card X source fn Y" is not a sentence; `source` clashes with `file.Source`. "Resource" is your own word, so better as the TYPE of the far end ("relies on resource D"). |
| 20 | **about / concerns** | card X is about paper P | Poor fit | Topic, not reliance; `concern` is a corpus retraction verb (`apply.rs`); today's MCP `refs` doc already says "concerns". Too vague to search by. |
| 21 | **affects** | card X affects fn Y | Poor fit | Azure "Affects / Affected by" links work item to work item (CMMI); implies change; wrong for papers. |

**Out:**
- **"needs":** it can mean a wait ("card X needs Y first" = cannot start until Y is done), which is BLOCKED BY's meaning (DL-469 item 1). It fails test 3.

**Left out:**
- **"anchored to":** clashes with GDD "region anchors" (HYLLA.md §1, GDD edit leg) and with this file's own "anchor" for the far end.
- **"built on":** past tense reads oddly on unstarted work; covered by row 5 ("builds on").
- **"involves", "employs", "taps", "pulls from":** less plain than row 1 and add nothing.
- **Duplicate proposals:** merged into one row each.

**What each name means, in plain words** (numbers match the table):
- *Means (1, relies on, Rec):* 'card Speed-up relies on parse_x'. Stored as relies_on; agent tool hylla_card_rely_on. Says real reliance, the opposite of a wait.
- *Costs (1):* Close to 'depends on', so the help text must say BLOCKED BY is the wait.
- *Opens or blocks (1):* No clash with any tracker or Hylla word. Fits code, files, data, papers.
- *Means (2, uses, runner-up):* 'card Speed-up uses parse_x'. Shortest; never an order; matches PROV-O 'used'.
- *Costs (2):* Weaker: a card can use a thing it could do without.
- *Opens or blocks (2):* Code links already have a 'uses' (DL-423 item 2), so docs must keep the two apart.
- *Means (3, draws on):* 'card Review draws on the 2024 papers'. Clearly a resource.
- *Costs (3):* Odd for a function; two words; clumsy tool name.
- *Opens or blocks (3):* Best fit for papers and research.
- *Means (4, works with):* 'card Report works with the sales DB'. One of your own starting words; neutral.
- *Costs (4):* Vague; sounds two-way.
- *Opens or blocks (4):* No clash.
- *Means (5, builds on):* 'card Extend-parser builds on parse_x'. Good for extending code or research.
- *Costs (5):* 'Build' can sound like compiling; wrong for papers you only read.
- *Opens or blocks (5):* No clash.
- *Means (6, consults):* 'card Review consults the 2024 papers'. Clear for research and databases.
- *Costs (6):* Sounds read-only; weak for code you will change.
- *Opens or blocks (6):* No clash.
- *Means (7, your own word):* Any word you like, including one ranked lower in the table (consumes, touches, grounded in, calls on, reads, informed by, targets, links to, requires, cites, references, related, concerns, affects). Choose 7, then write the word in the comment field under this box, or after the `>` in YOUR ANSWERS.
- *Costs (7):* A new word has not been checked against the seven tests above or the words Hylla already uses. That check has to run before it is built in.
- *Opens or blocks (7):* Sets the word for B5 the same as 1-6. 'resource' works better as the type of the far end ('relies on resource D') than as the link's word.

### Top 3

1. **relies on**
   - **For:** It names real reliance, the exact contrast with BLOCKED BY's wait (DL-469 item 1). It reads true for "card relies on `parse_x`", "card relies on the 2024 papers" and "card relies on the sales DB". No tracker link or Hylla token uses it.
   - **Risk:** It is close to "depends on", which trackers use for order. The label, the docs and the MCP tool text must say: blocked by = a wait; relies on = needs a real thing.
2. **uses**
   - **For:** It passes all seven tests. It is the shortest, it is never an order, and it has a standard meaning in W3C PROV-O (`prov:used`).
   - **Against:** It is weaker than reliance: a card can use a thing it could do without. It does not say whether the card only reads the thing or will change it; [B6](#b6)'s "plans" and "made" carry that.
   - **Docs must separate two senses:** the code-level "uses" in `edge.rs` (`ANNOTATES_VERB` doc) and DL-423 item 2, versus this board edge.
3. **draws on**
   - **For:** It is the clearest "resource, not order" wording, and the best fit for papers and research.
   - **Against:** It is two words, slightly odd for a function, and `hylla_card_draw_on` is clumsy.

**Storage note (not a naming choice):** whatever label wins, today every work edge is stored under `EdgeFamily::DependsOn` (`crates/hylla-work/src/lib.rs`). The label you see and the stored verb should both use the new word, so "depends on" stops meaning four things ([B4](#b4)).

- **Rec: 1, relies on.** You see 'relies on'; the database stores relies_on; the agents' tool is named hylla_card_rely_on. "uses" is the runner-up if you want the shortest word; "needs" is out because it can mean a wait.
  - *Why:* 'relies on': it says exactly 'this card needs a real thing that exists', the plain opposite of a wait. No tracker link or Hylla word uses it. Pick 'uses' if you want the shortest word.

- **Missing to decide:** no sample of the word on a real card. The reverse label (seen from the function, e.g. 'relied on by') is not proposed. YouTrack and Jira facts come partly from search summaries and a vendor blog.
- **Unblocks:** Wave 2, the one data step: the stored word for this link, and the name of the agents' tool (B5).

**Shapes:** none

---

<a id="sec-u"></a>
## U · Audit: a structured log

- **In short:** What is asked: context: what the Audit section is about and what to read first.
  - This section is the audit log. It is Hylla's record of what each agent did: which tools it called, which model and harness, how it ended.
  - You ruled it only records and never judges (DL-467 item 4), and one log per project (DL-301).
  - You ruled every database except settings is a graph (DL-466 item 1). Today the audit log is plain tables, not a graph.
  - Seven choices follow: what becomes a graph (U1), one log per project and how corpus stores are placed (U2, answered 2026-10-30), no judge inside (U3), where workflow events go (U4), what old links show after clean-up (U5), agents you start yourself (U6), how workflows search it (U7).
  - 4 need you: U1, U3, U6, U7.
  - Read first: U1. U4, U5, U7 and T7 all build on its answer. U3 needs nothing else, and today's engine still writes empty judging slots.
  - When it is built: mostly Wave 7 in the build order, with the workflow redesign. Two pieces come earlier: U2 in Wave 2, and U3's 'the engine stops judging' in Wave 3.
  - Example: 'which runs on bage used tool X and failed last week?'
- **Words used:**
  - *run*: one piece of agent work, with its tool calls inside.
  - *judge*: decide if a run went well. Your own workflows do this, not Hylla.
  - *retention*: how long old rows are kept.
  - *workflow*: agent steps you declare; Hylla runs them.

<a id="u1"></a>
### U1 · What the audit log holds, as a graph

- **In short:** What is asked: which parts of the audit log become graph nodes: every record (each tool call too), only runs and sessions (tool calls stay rows), or no change to storage plus a read-only graph view?
  - Every time an agent works, Hylla writes down what it did. That is the audit log.
  - Example: 'run 42: orch-main-1 worked on card 35a6123d' is one run. Inside it are maybe hundreds of tool calls, like 'read file X'.
  - You ruled every database except settings is a graph (DL-466 item 1). The audit log is plain tables today, on purpose ('deliberately a direct SQLite client', hylla-audit lib.rs).
  - The clean-up of old rows exists in code, but it is called only in tests. So today nothing deletes old audit rows.
  - Why it matters: U5 (clean-up), U7 (search) and T7 (one run record) all build on this choice.
  - Left alone: the audit log stays outside every graph, and DL-466 stays broken.
  - **Needs you:** when you said 'every audit store is a graph', did you mean the runs you click through (b or c), or every row (a)?
  - Comes with b: seven rules. Approve or strike each. The same seven, with the same numbers, are under Rec. (1) each run records who ran it, the harness and its version, where its model calls went and who served them, the model, what caused it, and its token counts by type; (2) cost = tokens x a price table you write, never built into the code; (3) nothing edits the log: only Hylla's runner writes it, and the only removal is the retention clean-up, written down in its own journal (gc_log: the list of what each clean-up deleted, and when); (4) the log holds no findings of its own (DL-467 item 4); (5) a link from the log to a card or file points at the exact version it saw; (6) one run record, shared with the board (T7); (7) field names follow a public standard for AI logs (OpenTelemetry GenAI), so the log can be exported later.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *audit log*: Hylla's record of what agents did: tools, model, harness, how it ended. It records. It never judges (DL-467 item 4).
  - *run*: one agent doing one job, start to end.
  - *session*: one agent's live connection to Hylla, recorded as a live run (see U6).
  - *tool call*: one action inside a run, like reading a file.
  - *node / edge*: a dot in the graph / a line between two dots.
  - *anchor*: a small node that holds the address of something in another database (F1).
  - *storage port*: the one shared layer Hylla's graph databases are written through.
  - *retention*: old audit rows are deleted after a time you set (30 days by default, or forever).
  - *append-only*: Rows are only ever added. Nothing is edited. The only removal is the retention clean-up.
- **Ruled:** every audit store is a graph (DL-466 item 1). "AUDIT IS A RECORD, NOT AN AGENT: a trail, like logs but more structured and easier to search, holding what ran, which tools, model and harness" (DL-467 item 4). Retention is settable (SPEC INV-214).
- **Code:**
  - "Deliberately a *direct* SQLite client, NOT the corpus `Storage` trait" ([lib.rs](crates/hylla-audit/src/lib.rs)).
  - Tables: `runs`, `tool_calls`, `contributions`, `workflow_admissions`, `workflow_audits`, `gc_log` ([migrate.rs](crates/hylla-audit/src/migrate.rs)). Every row has a `uuid`.
  - Already recorded: harness, model, outcome, failure detail, tool name, arguments, result digest and size, an error flag; `runs.transcript_xxh64`.
  - Gaps: `RunMeta.harness` is a bare name with no version; `usage_json` is "Opaque token-usage JSON, stored verbatim (never parsed here)", so it cannot be searched or summed ([model.rs](crates/hylla-audit/src/model.rs)).
    - `runs.model` is the route's declared model, copied as is (`model: route.model.clone()`, workflow.rs); shipped routes say `sonnet`. No column holds the address, the serving provider or the served model.
    - The direct-route client keeps only content, finish reason and usage from a reply ([openai_compat.rs](crates/hylla-llm/src/openai_compat.rs)). So DL-493's US-only rule cannot be checked from rows.
    - These two code facts come from a research pass; not re-read here.
- **Options:**
  - **a** every record becomes a dot in the graph, each tool call too. Large work. The shared storage layer cannot truly delete old rows today (checked only lightly). → changes [U5](#u5)
    - *Means:* Every record is a node, each tool call too. In the graph you click from a run to each tool call as its own dot.
    - *Costs:* Large. Retention must truly delete rows. The storage port only 'closes' a node: it hides it and keeps the bytes. A real delete would be new, in the layer the corpus and the board share. Not proven by a test.
    - *Opens or blocks:* Every tool call is clickable. U5 must be redone, because it assumes tool calls are plain rows.
  - **b** runs and sessions become dots in the graph, linked to the agent, the card, and pointers into other databases (anchors); each tool call stays a plain row, opened from its run.
    - *Means:* Runs and sessions are nodes; tool calls stay rows, listed from their run. You see 'run 42 by orch-main-1, on card X, model Y, ended ok'. Click it to get its list of tool calls.
    - *Costs:* Medium (research said medium to large; not measured).
    - *Opens or blocks:* Old tool calls can be deleted while the run stays (U5). One run record for the board (T7). Blocks: a single tool call is never its own dot.
  - **c** keep all the tables as they are; add a graph view, made from them, that only shows them and never changes them.
    - *Means:* Nothing is stored differently. The graph viewer shows runs and tool calls as dots, made on the fly from the tables.
    - *Costs:* Medium. Not proven that the shared code that walks the graph (the walker, F5) can read a view made on the fly.
    - *Opens or blocks:* No new delete needed. Audit is not written through the storage port. The research reads that as allowed (the 'same storage' rule was written for the board), but this is its reading, not a ruling.
- **Debaters:** All three reviewers agree: b, written before DL-467. Their "finding" nodes came from the retired planned-versus-done compare and are removed here.
- **Rec: b.** Runs and sessions become dots in the graph, linked to the agent and the card. Each tool call stays a plain row, listed when you open its run. Plus the seven rules below; approve or strike each.
  - *Why:* b. Tool calls are most of the data and must be deletable; a run is what a person clicks on. All three reviewers chose it (before DL-467). The seven rules below are the same seven, with the same numbers, as in the In short.
  1. **Each run records who and what:** the agent (its id, and its name at the time) · the session · the harness and its version · where its model calls went (Anthropic, a hosted router such as OpenRouter, or your own address) · the provider that served them · the model asked for and the model actually served · that service's request id, to match a run to its log and bill · the prompt set and its version · the workflow and its version · the event that caused the run (DL-311 item 1) · project, branch, card · start, end, how it ended, the error type · token counts by type (input, output, cache, reasoning). Each tool call keeps its name, its call id, its arguments, a short fingerprint of the result (digest) and its size, and whether it failed. OWASP asks for the application's name AND version ([OWASP logging](https://cheatsheetseries.owasp.org/cheatsheets/Logging_Cheat_Sheet.html)).
  2. **Cost** = token counts × a price table you write; no price is built into the code (HYLLA §1).
  3. **Nothing edits the log.** Only Hylla's runner writes it; no agent tool can. The only removal is the retention clean-up, and each clean-up is written in its own journal (gc_log: the list of what was deleted, and when). A test tries to edit a row and must be refused. OWASP: "Build in tamper detection", store logs read-only.
  4. **No findings of its own.** A workflow of yours that finds a problem writes it where it says, for example a board finding card ([B7](#b7)) that links to the run. OpenTelemetry keeps judging apart too: its evaluation result is a separate event, attached to what it judges ([GenAI events](https://github.com/open-telemetry/semantic-conventions-genai/blob/main/docs/gen-ai/gen-ai-events.md)).
  5. **Links point at the version they saw:** a link from the log to a card or file keeps the exact version it saw ([F3](#f3)); the board graph view shows that version.
  6. **One run record**, shared with the board ([T7](#t7)).
  7. **Field names follow a public standard** for AI logs (OpenTelemetry GenAI, still in development), so the log can be exported later ([agent spans](https://github.com/open-telemetry/semantic-conventions-genai/blob/main/docs/gen-ai/gen-ai-agent-spans.md)).
- **Needs you:** does "every audit store is a graph" mean the records you navigate, or every row?
- **Missing to decide:** nobody measured how big the log grows. Nobody tried giving the storage port a real delete. Not proven the walker can read option c's view.
- **Card:** none (new).
- **Unblocks:** Wave 7: the per-project audit log as a graph.
- **Depends on:** [P13](#p13) — the routing channel (DL-623 item 2) decides where model calls went, the serving provider, and the model asked for and served.
- **Depends on:** [P11](#p11) — P11 d and question 6 log which agent got which key name, and from what source; rule 1 has no field for it.
- **Depends on:** [I1](#i1) — rule 1 records the agent's id and its name at the time: I1's author model.
- **Depends on:** [T11](#t11) — 'every Allow or Deny is audited' needs a record kind rule 1 does not have.
- **Depends on:** DL-169 — a secret never reaches a log line; say whether tool arguments and error text are scanned before they are stored.
- **Note:** rule 1 has no field for which Claude account or profile a run used ([P12](#p12)).
- **Shapes:** [U4](#u4), [U5](#u5), [U7](#u7), [T7](#t7), [K6](#k6), [K7](#k7), [A3](#a3)

<a id="u2"></a>
### U2 · The corpus: how stores are placed

- **In short:** Answered 2026-10-30. Users choose database shards and separate stores. Content links across stores without copying. (One audit log per project is already ruled.)
  - Part 1 is already ruled: one audit log per project (DL-301). Nothing to decide there.
  - Part 2 was the corpus. It is no longer a shared-or-separate vote.
  - Users choose database shards and separate stores.
  - Content can be linked across stores without copying it.
  - Logical target identity and its version, git, snapshot and window information survive store placement.
  - Cross-corpus concept connections must work across shards, locally as well as in the organization design.
  - DL-301 (2026-09-08) gave each project its OWN corpus: 'hylla/projects/{name}/: the corpus database AND that project's audit.db'. The answer replaces that corpus half with user-chosen placement.
  - Today the code has one shared corpus file and one audit.db for everything (data_dir.rs).
  - Example: Hylla uses bage as a library. bage is ingested once, in whichever store the user chooses. Projects in other stores link to it; nothing is copied.
  - Why it matters: it decides where ingest writes, and what a search can see. The build order needs this in Wave 2.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *corpus*: the database of everything Hylla ingested: code, docs, papers, libraries.
  - *artifact*: one ingested thing, like a repo.
  - *resource*: another ingested database a project links to (DL-466 item 4).
  - *DL-301*: your ruling that put a corpus and an audit log in each project's folder.
  - *shard*: one of several database files that together hold a corpus. Links cross shards.
- **Ruled:** "Audit is PER PROJECT rather than global, ruled deliberately: a single ledger … makes 'what did this project's agents do' a FILTER rather than a SCOPE" (DL-301). The system log is its own (DL-450 item 4).
- **Code:** one `audit.db`: `DataDirs::audit_db` ([data_dir.rs](crates/hylla-config/src/data_dir.rs)).
- **Debaters:** Foundation and Person: per project. Path: no audit change in the board push.
- **The audit half (ruled, not asked):** per project (`audit:<uuid>`), built when the audit log is built. In the push, live runs only gain the agent UUID.
- **The corpus half (clash C1).** DL-301 also puts "the corpus database" per project: "Per-project state lives in hylla/projects/{name}/: the corpus database AND that project's audit.db". Your 2026-10-30 answer replaces it with user-chosen placement; DL-752 item 4 records that and amends DL-301's corpus half. Code today: one corpus.
- **Your answer (2026-10-30, card q-code-changes-projects-share-2026-10-30):** "we shard dbs more than copy. but things can be separate by design as a user choice. hylla-org will shard and use multiple dbs to create concept connections to many corpuses. users can do that locally as they want. they do NOT need to copy to do it!"
  - Users choose database shards and separate stores.
  - Content can be linked across stores without copying it.
  - Logical target identity and its version, git, snapshot and window information survive store placement.
  - Cross-corpus concept connections must work across shards, locally as well as in the organization design.
  - Versions, git hashes, snapshots and window ends make cross-store links straightforward.
  - Separate stores never require a library to be ingested twice.
  - The settled per-project board ([B1](#b1)) and per-project audit log stay as ruled.
- **What this means for the build:**
  - A store registry says which file holds each artifact ([F2](#f2)); links between stores cross files ([F1](#f1)).
  - A project lists the artifacts and resources it uses ([P2](#p2), [P5](#p5)), wherever they are stored.
  - A store's placement never grants access; reach is checked on its own ([L3](#l3)).
  - The old a/b vote (one shared corpus or one per project) is closed.
- **Needs you:** nothing more here.
- **Missing to decide:** not designed: the store registry rows for corpus shards, and how concept connections run across shards. Engineering, not a vote.
- **Card:** `8b5adad3` (earlier draft's B2), `d53ad635`; answer on q-code-changes-projects-share-2026-10-30.
- **Unblocks:** Wave 2, the one data step: corpus store placement and the registry rows, when the projects table lands.
- **Shapes:** [L3](#l3), [A2](#a2), [F8](#f8)

<a id="u3"></a>
### U3 · No judge built into audit

- **In short:** What is asked: ship one editable example 'judge' workflow (off by default), or ship none; and approve new wording for SPEC INV-209 and INV-215.
  - You ruled the audit log only records and never judges (DL-467 item 4).
  - Today, at the end of every workflow run, the engine stores a 'report' in the audit log. Its judging parts (findings, discrepancies, root cause) are always written empty; suspects are empty too, because no self-checks are claimed. Only each agent's share of the work is filled (audit_agent.rs, run_audit.rs).
  - If storing that report fails, the whole run fails (DeclaredRunError::Unaudited).
  - Already settled by your ruling, not asked: those empty judging slots are removed, in Wave 3 (the release point). The share of work stays.
  - Question 1: ship one example 'judge' workflow you can edit, off by default (1a, Rec), or none (1b)?
  - Question 2: two SPEC rules still describe judging. Approve the new wording (2a, Rec), or change its last line (2b):
    - INV-209, last clause, now: 'the failure taxonomy an end-of-workflow audit agent classifies against MUST be the DECLARED one'. New: 'any workflow that classifies failures MUST use a DECLARED taxonomy, with MAST shipping as a user-replaceable default definition. The engine classifies nothing itself.'
    - INV-215, now: 'The audit record is ground truth against which a self-reported verdict is checked. … a missing, truncated, or unmatched stream fails closed.' New: 'The audit record is the fact store a user's workflow may check a self-reported verdict against. The engine runs no such check. A missing or cut-short record still fails closed.'
    - Your choice on the last line: keep 'fails closed' (2a, as drafted), or change it to 'is reported but does not stop the run' (2b).
- **Words used:**
  - *judge workflow*: a workflow that reads the log afterwards and says what went wrong.
  - *finding / suspect / root cause*: Judging fields: 'this went wrong', 'this claim looks false', 'here is why'.
  - *contribution %*: How much of the result each agent wrote. HYLLA §1 requires it to be logged.
  - *MAST*: a published list of 14 ways multi-agent systems fail. Hylla ships it as a data file (mast.json).
  - *definition*: a workflow written as data you can edit, not compiled code.
  - *fails closed*: if the record is missing, the run counts as failed.
  - *SPEC INV-n*: a numbered rule in SPEC.md.
- **Ruled (not asked):** "Hylla builds no auditing agent into it" (DL-467 item 4). Broken if "the audit store runs judgement of its own" (DL-467).
- **Code — the judging runs today:**
  - Every finished declared run is judged: `audit_drive_end` (hylla-runtime [lib.rs](crates/hylla-runtime/src/lib.rs); hylla-cli `cmd/workflow.rs`) → `run_audit::audit_finished_run` → `record` ([run_audit.rs](crates/hylla-runtime/src/run_audit.rs)) → `audit_workflow` ([audit_agent.rs](crates/hylla-workflow/src/audit_agent.rs)).
  - It writes an `AuditReport` with `findings`, `discrepancies`, `suspects` and `root_cause` into audit.db's `workflow_audits` (`AuditDb::record_workflow_audit`). If that fails to record, the run fails (`DeclaredRunError::Unaudited`).
  - Suspects are empty today, because no self-reported checks are claimed.
  - `spawn_audit` has callers only in its `#[cfg(test)]` module. MAST is compiled in: `SHIPPED_MAST_TAXONOMY`.
  - So DL-467's broken-if is **live today**.
- **The designs** all had a planned-versus-done compare writing findings into audit. **DL-467 retires that.**
- **Options:**
  - **1a** Ship one example judge definition, off by default.
    - *Means:* Question 1. For example: after a run, read its log and post a 'finding' card if a step said 'tests pass' but never ran a test. It uses MAST as its list.
    - *Costs:* Write, test and keep one definition working.
    - *Opens or blocks:* The checking idea survives as your workflow, not engine code. Board Q29's judge items (O2) stay AFTER either way. Blocks nothing; it is off.
  - **1b** Ship none.
    - *Means:* Question 1. The judging code goes; nothing replaces it.
    - *Costs:* Least work.
    - *Opens or blocks:* No example to copy; MAST ships with nothing using it. HYLLA §1 and INV-209 already say a judge definition ships. That judge may mean one that picks the best of several agents' answers (as in fusion: merging several agents' answers into one), not one that reads the log. Not settled; if it is the same thing, 'none' breaks that rule.
  - **2a** Approve both new SPEC wordings as drafted, keeping 'fails closed'.
    - *Means:* Question 2. The two rules stop saying the engine judges. A run whose log record is missing or cut short still counts as failed.
    - *Costs:* A fault in the log itself stops runs, as it does today.
    - *Opens or blocks:* Every run that counts has a whole record, so a workflow that checks it later always has the facts.
  - **2b** Approve it, but a missing record only gets reported.
    - *Means:* Question 2. The run goes on; the missing record is reported loudly.
    - *Costs:* Some runs have holes in their log, so a later check cannot see what they did.
    - *Opens or blocks:* A broken log no longer stops your work.
- **Rec: 1a + 2a.** Ship one example judge definition, off by default; and approve both new SPEC wordings, keeping 'fails closed'.
  - *Why:* 1a: Hylla's defaults ship as editable definitions (HYLLA §1), and the log itself still judges nothing. The slots are written today, but they are empty. 2a: the log is the record of what every agent did (HYLLA §1, agent tool-call audit), and Hylla fails loud rather than carry on without a fact it needs (HYLLA §3). A run with no record could never be checked later.
  1. Keep recording facts: runs, tool calls, contribution % (HYLLA §1: "Per-agent contribution % is logged").
  2. The engine stops judging: the empty judging slots (findings, discrepancies, suspects, root cause) are removed from every run and from the table that stores the reports (workflow_audits). Card it now; build it in Wave 3, before release.
  3. MAST (the published list of ways agent teams fail) stays a list you can edit, which any workflow may use (DL-312).
- **Needs you:**
  - Question 1: ship one editable example definition that reads the log and judges (off by default), or remove the judging code and ship none? Rec: 1a, one example, since defaults ship as definitions (HYLLA §1).
  - Question 2: SPEC INV-209 names an "end-of-workflow audit agent"; INV-215 makes audit the "ground truth against which a self-reported verdict is checked". Both judge, so both need rewording under DL-467 item 4. Rec: 2a, keep 'fails closed'.
- **Missing to decide:** nothing says what happens to the reports already stored in the workflow_audits table. Not settled whether HYLLA §1's shipped 'judge' is this log judge.
- **Card:** `35a6123d` (board Q29 item 4).
- **Unblocks:** Wave 3: the audit engine stops judging every run. Wave 7: the audit log, with or without an example judging definition.
- **Depends on:** [B7](#b7) — 1a's example judge writes 'finding' cards; whether a 'finding' kind ships is B7's list.
- **Shapes:** [O2](#o2), [F10](#f10)

<a id="u4"></a>
### U4 · The workflow event log

- **In short:** What is asked: move the workflow event log (what caused each step) out of settings.db into the audit log during the workflow redesign? (Rec: a, all three designers agree; 'ok' accepts it.)
  - A workflow event is a record of 'this happened, so that step ran'. For example: 'card moved to Done' caused 'the review agent started'.
  - DL-311 makes these the record of cause: every step stores the id of the event that caused it ('ordering is not causality').
  - Today they sit in settings.db, in the workflow_events table with a caused_by column. The code says 'audit.db stays tool-call ground-truth only'.
  - settings.db is the one store that is NOT a graph (DL-466 item 1). So cause and effect live outside every graph.
  - The question: move them into the audit log, and when.
  - Left alone: you cannot walk in the graph from a run back to what caused it.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *workflow event*: A named happening that starts a workflow step.
  - *caused_by*: The stored link from a step to the event that started it.
  - *settings.db*: Hylla's settings file: rows only, never a graph.
  - *workflow redesign*: The planned rework of how workflows run. In the build order it is Wave 7, together with the audit graph.
- **Code:** `workflow_events` lives in `settings.db` ([migrate.rs](crates/hylla-settings/src/migrate.rs)). Settings is not a graph (DL-466 item 1); DL-311 (a) makes events the causal record.
- **Debaters:** All three reviewers agree: move it into the audit log in the workflow redesign, not in the current board work.
- **Options:**
  - **a** Move them into the audit log during the workflow redesign.
    - *Means:* Each event becomes a node in the project's audit graph, with edges to the steps it caused.
    - *Costs:* Moves a table the workflow engine reads and writes. Done once, together with the redesign.
    - *Opens or blocks:* One walk: cause, then run, then tool calls. Nothing changes during the board work.
  - **b** Move them into the board's graph, beside the run node.
    - *Means:* An event sits next to the card or run it drives (research option BA2-c).
    - *Costs:* Similar move. It puts history into the board.
    - *Opens or blocks:* Conflicts with T7 and U1, which make audit the owner of runs.
  - **c** Leave them in the settings file (settings.db).
    - *Means:* No change.
    - *Costs:* None now.
    - *Opens or blocks:* settings.db keeps holding history, not settings, and the record of cause stays outside the graph (DL-466).
- **Rec: a.** Move the workflow events (the record of what caused each step) into the audit log, during the workflow redesign (Wave 7), not in the current board work.
  - *Why:* All three reviewers chose to move them into audit, in the workflow redesign, not in the board push. Audit is the place that reads cause (DL-311), and doing it with the redesign avoids touching the engine twice.
- **Missing to decide:** No size estimate and no date for the workflow redesign.
- **Card:** none.
- **Unblocks:** Wave 7: the workflow event log moved into the audit log.
- **Shapes:** none

<a id="u5"></a>
### U5 · Retention against links

- **In short:** What is asked: when retention deletes old tool calls, what does a link to that run show? Rec: the run stays and the link says 'pruned on <date>'.
  - Old audit rows are deleted after a time you set. The default is 30 days, and 'forever' is allowed (model.rs).
  - Each clean-up is written down in a journal table, gc_log.
  - Things will point at runs: a card's link to the run that did its work (T7), or a finding card a workflow wrote.
  - Example: card 'fix paste' links to run 42. Two months later, run 42's tool calls have been cleaned out.
  - The question: what does that link show then?
  - Left alone: the link could open nothing, with no reason given.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *retention*: How long audit rows are kept before deletion. It is a setting (SPEC INV-214).
  - *prune / GC*: The clean-up that deletes rows older than the retention time.
  - *gc_log*: The journal of what each clean-up deleted, and when.
  - *tombstone*: A small marker left where something was deleted, saying when.
- **Options:**
  - **a** Tool calls are deleted; the run stays; the link says 'pruned on <date>'.
    - *Means:* You still see who ran, which model, the outcome and the card. Only the step-by-step tool calls are gone. The date comes from the clean-up journal (gc_log).
    - *Costs:* Small. Run nodes pile up forever, and that size is not measured.
    - *Opens or blocks:* Needs U1 = b (runs are dots in the graph, tool calls are plain rows). Under U1 = a this does not work as written.
  - **b** Never delete a run that something links to.
    - *Means:* The clean-up skips any linked run (research option BA11-a).
    - *Costs:* A linked run's whole stream is never deleted, so the log grows.
    - *Opens or blocks:* Retention no longer means what it says: your setting is quietly not applied to linked runs.
- **Rec: a.** Old tool-call rows are deleted on schedule; the run itself stays; a link to that run says "pruned on <date>" (pruned: cleaned out). The date comes from the clean-up journal (gc_log: the list of what each clean-up deleted, and when). Leaving such a marker is the usual practice (a 'tombstone'). All three reviewers agree.
  - *Why:* A link never breaks silently, and retention still frees the bulk (the tool calls). A tombstone is the usual practice. All three reviewers agree.
- **Missing to decide:** How much space kept run nodes take over time is not measured. Whether the 30-day window is a settings row you can change in the app is not proven.
  - Retention reaches only audit.db. A hosted service keeps its own records: OpenRouter keeps call metadata, and no prompts unless you opt in (its privacy docs, checked 2026-10-11). Say so where retention is set.
- **Card:** none.
- **Unblocks:** Wave 7: what a link to a cleaned-out run shows.
- **Depends on:** [T7](#t7) — the tombstone is about a card's link to its run; under T7 1b the board keeps its own run, and nothing says what it shows after a prune.
- **Depends on:** DL-480 item 3 — direct-route bodies compact to counts after 7 days and delete after 30, cleanup only after app approval; this rule must match it.
- **Shapes:** [T12](#t12)

<a id="u6"></a>
### U6 · Interactive agents in the log

- **In short:** What is asked: make it a rule that agents you start yourself (like your orchestrator) are logged as live runs when they call Hylla, under their agent id?
  - HYLLA §1 says audit records 'every spawned agent'. Spawned means Hylla started the agent itself, for example in a workflow.
  - An agent you start yourself in a Hylla terminal, like your orchestrator, is not spawned by Hylla. So the rule does not cover it.
  - But the code already logs it. When such an agent calls Hylla's MCP tools, the MCP server records a 'live run' and each Hylla tool call (hylla-mcp lib.rs, AuditDb::start_live_run).
  - The question: make that a rule? Every agent that uses Hylla over MCP is logged as a live run, under its agent UUID (I2).
  - Only you can rule this: it widens a ruled scope.
  - Left alone: the code does it, but no rule says it must, so it could be dropped without anyone noticing.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *spawned agent*: An agent Hylla launches itself, in its own sealed folder.
  - *interactive agent*: An agent you start yourself in a terminal.
  - *MCP*: How an agent calls Hylla's tools.
  - *live run*: Audit's record of a session that is still talking to Hylla.
  - *agent UUID*: A unique id for each agent (DL-438 item 4).
- **Q:** HYLLA §1 audits "every spawned agent". An orchestrator you start in a terminal is not spawned by Hylla.
- **Code:** `AuditDb::start_live_run` already records live MCP sessions; MCP serve calls it ([lib.rs](crates/hylla-audit/src/lib.rs); hylla-mcp lib.rs).
- **Debaters:** Person: a live session is a run. Others silent.
- **Best practice:** an agent UUID per session maps onto OpenTelemetry `gen_ai.agent.id`, `gen_ai.conversation.id` and `mcp.session.id`.
- **Rec:** yes; every agent that calls Hylla's tools (over MCP) is logged as a live run, filed under its agent id (agent UUID, [I2](#i2)). **Needs you** (it widens a ruled scope).
  - *Means (yes, Rec):* Your orchestrator's Hylla calls (card moves, searches) are in the audit log under its agent id.
  - *Costs (yes):* The log grows with every interactive session; no figure. Your own sessions' Hylla calls are recorded, arguments included.
  - *Opens or blocks (yes):* T7 gets one run record per agent, and U7 can search by agent. Matches the usual OpenTelemetry fields (agent id, conversation id, MCP session id).
  - *Means (no):* Live-run recording is removed or made optional.
  - *Costs (no):* A code change to remove it.
  - *Opens or blocks (no):* The board cannot show what your orchestrator did through Hylla.
  - *Why:* Yes. The code already does it, and it matches common practice (OpenTelemetry gen_ai.agent.id, mcp.session.id). One reviewer (Person) said a live session is a run. The other two said nothing.
- **Missing to decide:** No storage figure, and no privacy view. Only Hylla's own tool calls are seen for an interactive agent; its file edits and shell commands are not. That is inferred from where live tool calls are recorded, not tested.
- **Card:** none (raised in [whole-terminal](.hylla/evidence/2026-10-02-planning/whole-terminal.md) §4.4).
- **Unblocks:** Wave 7: agents you start yourself are logged as live runs.
- **Depends on:** DL-624 items 4 and 6 — your own terminals are sandboxed and all traffic passes valv, so an interactive agent's model calls can be captured too ([K7](#k7) a).
- **Shapes:** [K7](#k7), [T7](#t7)

<a id="u7"></a>
### U7 · How your workflows search the log

- **In short:** What is asked: how may your workflows search the audit log (fields, plus keywords, plus meaning), and may a workflow search other projects' logs?
  - Your workflows read the audit log to see what went well and wrong (DL-467 item 4). Your words: 'more structured than even most structured logs and easier to search!'
  - Today an agent can only look up by one exact id: a workflow, an agent or a run (three MCP tools, audit.rs).
  - Example you cannot do today: 'every run in project hylla last week where a tool errored'.
  - Question 1: what kind of search? 1a fields · 1b fields plus keywords · 1c fields, keywords and meaning. Rec: 1b, built with the audit log (Wave 7).
  - Question 2: may a workflow search other projects' logs? 2a own project only · 2b across projects. No Rec. Precedent, not a Rec: Tillsyn searched per project, with cross-project as an opt-in.
  - Left alone: 'easier to search' is simply not true.
- **Words used:**
  - *field search*: filter by named fields, like tool, model, outcome, time.
  - *keyword search*: find words inside text, like an error message.
  - *meaning search*: find things by what they mean, using embeddings (number fingerprints of text).
  - *hook*: a small script a workflow runs at set moments.
  - *NO SILENT CAPS*: if results are cut short, Hylla says so.
- **Q:** Your workflows read the log to see what went well and what went wrong. How do they find what they need?
- **Ruled:** "easier to search … People and their agents read it in their own Hylla workflows" (DL-467 item 4). Your words: "more structured than even most structured logs and easier to search!" The system log is "searchable by SQL and by embedding" (DL-450 item 4).
- **Code:** the MCP audit tools look up by exact id only: `hylla_audit_query_workflow` (`workflow_id`), `_agent` (`agent_id`), `_run` (`run_id`), each with a `limit` ([audit.rs](crates/hylla-mcp/src/tools/audit.rs)). No search by tool, model, harness, outcome, card or time.
- **Options:**
  - **1a** Search by named fields only.
    - *Means:* Search by tool, model, harness, outcome, error type, card, agent id, project or time range, on MCP and in hooks. Any limit is reported (NO SILENT CAPS).
    - *Costs:* Harness version and token counts must first become real fields (U1); today token use is an unread JSON blob (usage_json).
    - *Opens or blocks:* Covers 'last week, errored'. Needs U1 = b.
  - **1b** Fields, plus keyword search over arguments and error text.
    - *Means:* All of 1a, and also find words inside tool arguments and error text.
    - *Costs:* A word index over arguments, which can be large. Not sized.
    - *Opens or blocks:* Lets you find 'permission denied' anywhere.
  - **1c** Fields, keywords, and search by meaning.
    - *Means:* All of 1b, and also find 'runs like this one' (embeddings). DL-450 item 4 already asks for this, but only for the system agent's log.
    - *Costs:* An embedding for every row. If embeddings fail, the write fails loudly (HYLLA §1).
    - *Opens or blocks:* The same search as the system log.
  - **2a** A workflow searches only its own project's log.
    - *Means:* No workflow sees another project's log.
    - *Costs:* None.
    - *Opens or blocks:* Matches DL-301's per-project audit. No comparing across projects.
  - **2b** A workflow may search other projects' logs.
    - *Means:* One workflow can look across several projects' logs.
    - *Costs:* Needs a reach rule for audit (DL-438: own level and below).
    - *Opens or blocks:* Lets you compare across projects. Every result must name its project.
- **Rec: 1b.** Search by named fields plus words in the text, both built with the audit log (Wave 7). Meaning search (1c) only if you want it beyond the system log. No Rec on question 2: it sets who may see across projects, and 2b needs a new rule on which projects' logs a workflow may read (a reach rule). No ruling gives one (DL-438 covers cards).
  - *Why:* The build order puts all of U7 in Wave 7, when the audit log is built, so nothing is built 'now'. Fields answer 'last week, errored'; keywords find an error message anywhere. Every result names its project (DL-301).
- **Needs you:** may one workflow search across projects' logs, or only its own?
- **Missing to decide:** no cost for b or c. No Rec on cross-project search.
- **Card:** none (new).
- **Unblocks:** Wave 7: searching the audit log by named fields and by words.
- **Depends on:** [B14](#b14) — B14 is ruled: a failed embed fails loud at ingest, search falls back and warns (DL-623 item 4); a declared limited ingest is allowed (DL-625 item 4). 1c must say the same.
- **Depends on:** [L3](#l3) — cross-project audit search (2b) needs a reach rule for audit (DL-438); L3 is where reach is enforced.
- **Depends on:** [B15](#b15) — B15 rules one search call and one ranking; say whether audit search joins it or is its own tool.
- **Depends on:** [S6](#s6) — the cross-project question is asked three times: S6 w-yes, U7 question 2, B15 (DL-423 item 6); answer it once.
- **Shapes:** none

---

<a id="sec-k"></a>
## K · Keys, egress and capture (valv)

- **Process visibility and declared actions (DL-637):** plan with the developer and Valv first, then Hylla. This extends the planning agenda; it does not authorize Valv implementation.
  - Distinguish process state, connection state and API/run completion. Show observed facts separately from inference and unknown outcomes; no schema is selected by that distinction.
  - A missing API completion notice is not proof that work continues. Valv must support visibility into the agent process so the declared policy can act on useful evidence.
  - Settings and workflow definitions must let users declare the relevant signals, timer limits and actions: kill, escalate or another declared action. No fixed timeout value, blanket timeout or automatic kill is implied.
  - Roadmap, with a prerelease review if the lifecycle gap matters sooner. The [I4](#i4) process-exit default remains provisional, not the final universal policy.
  - Acceptance to design: actual completion with a missing notice; a live process with a dropped connection; a declared timer firing and escalating; a kill only when declared; restart and unknown outcomes without invented success. Check ordinary completion as well as each failure path.
  - **Cards:** `5055f69e`; `25325868` (Valv planning discussion).
- **In short:** Valv's vault and guard requirements are ruled (DL-621, DL-622, DL-624, DL-626). The local-CA walkthrough and process-observation design still need joint planning.
  - **What valv is (ruled):**
    - A vault for your secrets, inside Hylla. Not a router, not a network gate, not a second "auto mode" (DL-621 item 2, DL-624 item 4).
    - A crate in Hylla's process. Its own repository exists only so others can use and harden it. A separate process comes only if evidence after MVP warrants it (DL-622 item 2, DL-624 item 1). Mac only (DL-553 item 2).
    - **The only holder of keys.** It puts a held key into a call as the call leaves (DL-622 item 1, DL-624 item 2).
    - Hylla's settings label it **"Valv (Vault)"** (DL-624 item 2).
    - Everything runs on your Mac; never a hosted security service (DL-621 item 3).
    - MVP for the product; Hylla's MVP waits on it (DL-621 item 1, DL-624 item 8).
    - **Our own development of Hylla keeps today's setup until valv ships.** Until then DL-206 item 4 stands (DL-624 item 8).
    - Routing (addresses, models, pickers, the ChatGPT sign-in route) is Hylla's own, not valv's: [P13](#p13) (DL-621 item 2, DL-623 item 2).
  - **What valv guards at MVP (ruled, DL-624 items 4-6):**
    - Only the secrets it holds. It redacts them from outgoing calls and stops agents reading them (DL-624 item 4).
    - Its sandbox also stops tool calls that could harm your system (DL-624 item 4).
    - Agents keep the internet, search and their tools.
    - It sees all traffic, so it gives Hylla what Hylla needs to audit agents.
    - Known keys and your personal data are redacted by default. The call still goes, and you get a loud warning.
    - Something that looks like a real key fails loud by default. Declared test fakes are excluded.
    - Strict by default. The app that uses valv can configure all of it. Valv's docs describe it for every consumer.
    - Valv's docs and CONTRIBUTING ask whether valv should guard more.
  - **Keys (ruled, DL-624 items 2-3):**
    - Each key is stored once. A project, level, space, agent or applet holds a mapping (a pointer) to it, so a rotated key changes everywhere at once.
    - Many stored keys may map to one name a project expects, e.g. three OpenRouter keys, each able to become `OPENROUTER_API_KEY`. A mapping changes only when you see it and approve it.
    - Agents see only a key's name and description, never its value.
    - You may export a key. Valv refuses first, with an error and a warning; then you decide.
  - **The phone, the reveal and the record (ruled, DL-626, card e5735f9e):**
    - The phone can do everything "Valv (Vault)" allows on the Mac, including making a new key after a leak. It needs Face ID plus your Hylla identity. Securing the phone is your job, as for a banking app; the docs say so. This narrows DL-349 item 4: that rule covers the hidden API-key chat only ([K11](#k11); DL-626 item 1).
    - To see a redacted value takes biometrics: Touch ID on the Mac, Face ID on iPhone and iPad, in Hylla's own window. There is no typed "sudo" key. Your passphrase stands in only until Hylla is signed ([K8](#k8); DL-626 item 2).
    - MVP supports devices with biometrics only (DL-626 item 2).
    - Known weakness: an AI that controls your computer. The docs state it, and CONTRIBUTING asks for help to harden it (DL-626 item 2).
    - Valv captures each model call; Hylla stores it, one record per call in Hylla's audit ([K7](#k7); DL-626 item 3).
  - **For the walkthrough (one item):** a local certificate authority (CA) for non-model HTTPS. Valv needs it to redact personal data in those bodies, and to keep Remote Control working beside valv ([K8](#k8)).
    - **A tension inside this item:** Hylla's routing channel must use no CA intercept ([P13](#p13), card 0ba2de31). Valv's local CA reads TLS bodies. Settle both together.
  - Its job: agents USE secrets without SEEING them. Only you read, see or edit a secret (DL-553 item 3).
  - **The chain:** agent → Hylla's routing ([P13](#p13)) → valv (redact, release the key, capture) → provider or hosted router.
  - **Planning only.** Valv has no code. No code before you approve its plan (valv `CLAUDE.md`, "Order of work").
  - Read first: K1. Most boxes build on it.
  - Your 14 answers are on card 003ef3d1 ("Valv in plain words: your 14 answers"). The older card 'Q: VALV — all 14 decisions…' (98335ecd) is replaced by it.
  - Example: a summary call leaves your Mac. Valv puts the OpenRouter key in on the way out, redacts any held secret in the body, warns you, and hands a stripped copy to the audit log. Nothing that asked for the call ever held the key.
- **Context:**
  - **What valv is, in your words (relayed by valv's session, 2026-10-11):**
    - A layer around the shell. Nothing secret is ever exported: no env, file, log or terminal output. That holds for agents and for a person in that shell.
    - All traffic from a valv shell passes through valv. Valv alone puts a key in the one place it belongs, an HTTP header, as the request leaves.
    - The core is the vault plus its release rules. The guard ("catch what you missed") is the second layer.
    - Capture is a by-product. The app using valv can subscribe to it.
    - Your sensitive data (emails, names, client names) is stored in valv too, so the outbound scan matches it exactly. Look-alike checks are best effort.
    - "Like sudo" means only: you decide when keys are available; otherwise calls fail loud. It is not a sudo password.
  - Six parts, from valv's own plan (valv `ARCHITECTURE.md`): vault, levels, inject, guard, capture, and system access per level.
  - In planning, valv's session gives way to Hylla's orchestrator, then the planner (valv `CLAUDE.md`, "Working with the other sessions").
  - The local scan runs before any hosted hop. Model choice stays with Hylla's routing, never valv.
  - **Today's exposure, read in the code:**
    - Shipped Claude Code agents sign in by subscription. No model key is in their environment (`"api_auth_mode": "subscription"`, `"api_key_env_var": null` in [harness_profiles.json](crates/hylla-settings/seed/harness_profiles.json)).
    - The shipped floor gives them no built-in tool: `--tools ""`, "no builtin tool at all", only `mcp__hylla__*` ([claude.rs](crates/hylla-harness/src/adapters/claude.rs)).
    - What can still leak:
      - MCP server secrets, put into the agent's environment (`add_server_secrets`, [workflow.rs](crates/hylla-harness/src/workflow.rs));
      - a floor that hands tools back. A token the floor does not vouch for is refused (DL-375), and DL-375 records a plugin hook running shell outside the tool surface;
      - your own terminals, which inherit your shell's keys ([P11](#p11)).
  - **What it depends on in Hylla:**
    - each spawned agent's RunDir and its own settings, a shipped default definition (SPEC INV-200; its gate test still owed). The direct route runs in-process with no RunDir (DL-478 item 2, DL-480 item 2); valv reaches it through Hylla's HTTP client;
    - key NAMES only in settings.db, values from the environment at spawn (DL-164, DL-206, SPEC INV-205);
    - the audit log (SPEC INV-213, INV-214), and full request and response bodies on the direct route (DL-480 item 3; not built, card 4ed80513);
    - lagom gating Hylla's spawned agents (SPEC INV-201, DL-197); the direct route uses in-process tools, not lagom (DL-480 item 2). Valv must not depend on lagom (DL-553);
    - the trust prompt before ingest or opening a file (DL-420, DL-428).
  - **MVP:** Claude Code only, proven (DL-417). All of valv is MVP (DL-621 item 1).
    - Scoped keys (RM34) split in two (orch's split of the old valv card's item 6): **6a**, binding a key per project, level, space, agent or applet; **6b**, short-lived per-task keys, after MVP (DL-624 item 7).
    - **6a is MVP, ruled (DL-624 item 3).** Your answer 5 on card 003ef3d1, to "Yes, at launch": "each project, level, space, or agent, or applet, gets its own set of keys. Those can be simple pointers to the global valv…" ([K1](#k1)). Only 6b, short-lived minted keys, stays later (DL-624 item 7).
  - Your two guides shape K2, K3, K5, K8 and K10. Both are in `.hylla/attachments/`:
    - the OpenRouter guide (with OpenCodex): "OpenRouter Claude Code Guide.md";
    - the OrcaRouter guide (security): "OrcaRouter Security and Privacy Guide.md".
  - Their vendor claims were checked on 2026-10-11; about 30 hold. Two lines in the OrcaRouter guide's section 2 do not: the key is not generated at startup (its .env.example: "Generate once and keep stable"), and what the pepper protects is not stated.
  - Routing (addresses, models, pickers) is Hylla's own, not valv's: [P13](#p13).
  - Not in this section: valv's folder and macOS permissions per level (its part 6). See [T9](#t9) and [T11](#t11). It goes to the joint valv talk.
- **Valv's design after your answers (planner and orch, 2026-10-12; follows DL-624 items 4-5; not a DL itself):**
  - **Egress is open, but it goes THROUGH valv.**
    - Model calls keep the base-URL path to valv (round 3): plain HTTP to valv on your Mac, then TLS to the provider.
    - Other hosts go through valv's proxy. They are not blocked.
  - **Server-side tools are allowed.** Valv scans and redacts them inside the model request, like the rest of the body.
  - **Blind spot:** without a local CA, valv cannot read the body of non-model HTTPS. So redacting your personal data there needs a local CA. That is the walkthrough item above.
  - **Not chosen (DL-624):** "MVP egress = model route only" (valv's round 3).
  - **Not chosen (DL-624):** "deny server-side tools" (valv's round 3, request shape).
  - **Not chosen (DL-624):** "agent network = model API only" (the old K8 Rec and the old valv card's item 7).
- **Valv's round-3 design (proposed by valv's research, 2026-10-12; not ruled; read with the lines above):**
  - The sandbox is the wall. The scan is a tripwire. Since DL-624, the wall guards held secrets, not the network. It also stops tool calls that could harm your system (DL-624 item 4).
  - Round 3's network line (the model route only, no tunnel, no local CA) is not chosen (DL-624 item 4).
    - Shipped agents run no builds: they have no shell (`--tools ""` in [deny_sets.json](crates/hylla-settings/seed/deny_sets.json)).
  - **Request shape:** the model route takes POST `/v1/messages` (and `count_tokens`), matched by path.
    - Round 3 refused server-side tools, `mcp_servers` and `container` by body shape. Not chosen (DL-624): they are allowed, and valv scans and redacts them inside the request.
    - **No pinning of `anthropic-beta` values.** Anthropic's gateway guide: "Forward the header verbatim; don't allowlist individual values." A pinned list would break on each Claude Code release. Every value is logged.
  - **Scan:** one multi-pattern pass (aho-corasick) over body, path, query and headers.
    - It looks for each held value, its base64 forms at 3 offsets, and a per-run canary; plus a `\u00XX` escape check and about 5 prefix rules.
    - A held key or your personal data is redacted, the call goes, and you get a loud warning (DL-624 item 5).
  - **Process control, split:** a kernel rule (a process may signal only inside its own sandbox) and a per-run profile with a nonce.
    - Valv stops only its own children. Everything else is a Hylla button ([T11](#t11)).
    - A process registry, grants and an MCP stop tool come later.
  - **A spend cap per run.** Claude Code's `processWrapper` exists (checked by valv), so background sessions are wrapped too.
  - **Reads are denied by default.** Anthropic's `srt` allows all reads by default; round 3 does not. Since DL-624, the sandbox must stop reads of held secrets; a wider read deny would block tools that reach no held secret ("Broken if" of DL-624). For the walkthrough.
  - **WebFetch preflight:** WebFetch fetches the page itself and sends the hostname to api.anthropic.com, both outside the base URL (Anthropic docs). Since DL-624 both are allowed and go through valv's proxy. WebSearch is a server-side tool: allowed, and scanned inside the model request. Shipped agents have neither tool.
  - **Hylla-side change owed:** `add_server_secrets` ([workflow.rs](crates/hylla-harness/src/workflow.rs)) puts MCP secret VALUES into Claude Code's environment, so mcp.json can expand `${NAME}`. Under DL-622 that moves behind valv.
  - **Tool search:** behind a base URL that is not Anthropic's, Claude Code turns tool search off; `ENABLE_TOOL_SEARCH=true` turns it back on if valv forwards the beta header, `defer_loading` and `tool_reference` (Anthropic docs). Not a blocker for agents. A floor cannot declare it today: `FLOOR_ENV_SWITCHES` ([deny.rs](crates/hylla-harness/src/deny.rs)) allows only five off-switches (DL-387 item 4).
  - **Remote Control:** unavailable behind a base URL that is not Anthropic's, even with a claude.ai sign-in (Anthropic docs).
    - Hylla's product agents do not use it.
    - Your own Claude sessions did (the Claude app and claude.ai). Hylla's phone terminal mirror is Hylla's own link and is not affected (DL-349).
    - **Ruled (DL-624 item 9):** Remote Control is off on your machine, at your request.
    - Valv could pass traffic beside Remote Control as an HTTPS proxy with a local CA, with the base URL left as Anthropic's. Claude Code's docs support that proxy setup. Untested; research, not ruled. Same walkthrough item as the local CA.
  - **The board MCP:** spawned agents reach it over stdio (claude → `hylla lagom-gate` → `hylla serve`), so valv never sees that traffic. Under an OS sandbox, `hylla serve` still needs its data files and network to the embedding provider, because a summary is always embedded (DL-320 item 3). Inferred, not probed.
- **For the walkthrough:**
  - **A local CA for non-model HTTPS** (one item): needed to redact personal data in those bodies, and for Remote Control beside valv.
    - It pulls against [P13](#p13)'s "no CA intercept" for the routing channel (card 0ba2de31). Name both: does valv's CA cover only non-model hosts, so the model route stays free of any intercept?
  - Valv's round-3 judge wanted a separate broker process. Settled: a crate in Hylla's process; a separate process only if evidence after MVP warrants it (DL-624 item 1). Red-team test (a) checks a same-user agent cannot reach the key ([K10](#k10)).
  - Valv's round-3 judge proposed cuts to valv's MVP. DL-621 item 1 rules all of valv is MVP; DL-624 sets what valv is and isn't.
- **Asked on the board:**
  - card 003ef3d1 ("Valv in plain words: your 14 answers"): answered; 11 ruled in DL-624, the last 3 in DL-626.
  - card "Q: valv — 3 last yeses" (e5735f9e): answered (DL-626).
  - card 'Q: VALV — all 14 decisions…' (98335ecd): replaced by 003ef3d1.
  - card 3b44acab, unlocking valv before Hylla is signed: answered on 003ef3d1 item 1 (a passphrase now; Touch ID later).
  - card fcdd8c97, sandboxing your own terminals: answered (DL-621 item 4, narrowed by DL-624 item 4; strict by default, DL-624 item 6).
  - card 3e260a66, valv's next research round: answered yes; round 3 ran and ends with an "is / isn't" list for the walkthrough.
- **Words used:**
  - *valv*: a vault with a release channel, plus the sandbox and the scan. A crate inside Hylla's process. Not a router, not a network gate. Settings call it "Valv (Vault)".
  - *the only key holder*: no other store keeps a key valv holds; an export needs your decision after an error and a warning.
  - *mapping*: a pointer from a project, level, space, agent or applet to one stored key, under the name that place expects.
  - *redact*: replace a secret in an outgoing call with a blank; the call still goes.
  - *look-alike*: something shaped like a real key that valv does not hold. Declared test fakes are not look-alikes.
  - *reveal*: the deliberate step to see a redacted value: Touch ID or Face ID (DL-626 item 2).
  - *local CA*: a certificate authority on your Mac, so valv can read HTTPS bodies to hosts other than the model route.
  - *OpenRouter guide*: `.hylla/attachments/OpenRouter Claude Code Guide.md`.
  - *OrcaRouter guide*: `.hylla/attachments/OrcaRouter Security and Privacy Guide.md`.
  - *withdrawal*: valv puts a held secret into an outgoing call (e.g. its header) at the moment it leaves; the caller never holds it.
  - *vault*: valv's own encrypted database of secrets, separate from settings.db.
  - *release rules*: when and to whom valv lets a key be used.
  - *inject*: valv adds the key to the outgoing request; the caller never had it.
  - *guard / scan*: a fast local check of outgoing traffic for secrets and personal data.
  - *capture*: valv copies model traffic, strips secrets, and hands it to Hylla's audit.
  - *egress*: any network traffic leaving the agent. Open, but through valv (DL-624 item 4).
  - *jail / sandbox*: an OS limit on what a process can reach. Your word: "really its a sandbox right?" Valv's sandbox stops reading held secrets and actions that could harm your system (DL-624 item 4).
  - *gateway*: a third-party service between caller and provider that routes and often holds keys (OpenCodex, OrcaRouter). Not in the plan: routing is Hylla's own ([P13](#p13)).
  - *tripwire*: a check that catches a leak the wall missed, and alerts. It is not the wall.
  - *hosted hop*: any service off your Mac that sees the request (OpenRouter, a hosted router).
  - *provider*: the company that runs the model (Anthropic, OpenAI, ...).
  - *subscription route*: Claude Code signed in with your Claude account, no API key (DL-384 item 3).
  - *direct route*: Hylla's own HTTP call to an OpenAI-compatible endpoint, no harness (DL-478).
  - *red-team list*: the attacks valv must be shown to stop, run for real.

<a id="k1"></a>
### K1 · What of valv Hylla's MVP needs

- **In short:** What is asked: answered. Hylla's MVP waits on valv, and all of valv is MVP (DL-621 item 1). What valv is and isn't is now set by DL-624.
  - **Your answer (card 03fc4e1a, 2026-10-12):** "hylla waits on valv … we want it all, and it is all mvp! … we need to discuss and decide what valv actually is, and isn't!"
  - **Since DL-624:** valv is MVP for the product; our own development of Hylla keeps today's setup until valv ships (item 8).
  - **Scoped keys (RM34), split (orch's split of the old valv card's item 6):**
    - 6a, a key bound per project, level, space, agent or applet: MVP, **ruled** (DL-624 item 3). Your answer 5 on card 003ef3d1, to "Yes, at launch": "each project, level, space, or agent, or applet, gets its own set of keys. Those can be simple pointers to the global valv…"
    - 6b, short-lived minted per-task keys: after MVP (DL-624 item 7). Only these stay later.
  - The text below was written before your answer. It stays for the record.
  - Valv has six parts. Hylla could ship with none, some, or all.
  - At MVP the exposure is narrow: no model key sits in a shipped agent's environment (see "Today's exposure" above).
  - What remains: MCP server secrets in the agent's environment, floors that hand tools back, and your own terminals.
  - Scoped keys are roadmap (RM34). [P11](#p11) question 1 asks the same "MVP or roadmap" question. This box holds the one Rec for both.
  - One proposed order, from the planning brief only: launcher, jail and key broker first; scan and capture after.
    - Card 2173ecbb lists the Hylla-side work (signing, one launcher, socket deny, a sandbox nesting test) but gives no order.
  - Example: with a, Hylla ships with today's names-only keys, the gap written down. With b, no Hylla agent or terminal ever holds a key.
- **Words used:**
  - *launcher*: the one call that starts every agent and terminal through valv.
  - *broker*: the part that holds keys and adds them to requests.
- **Ruled:**
  - All of valv is MVP; Hylla's MVP waits on it; what valv is and isn't is decided first, in the walkthrough (DL-621 items 1 and 5).
  - Valv is a crate only for MVP; Mac only (DL-553 item 2).
  - Hylla uses all of valv through its settings (DL-553 item 4).
  - Scoped credentials were roadmap (RM34, dev-ruled 2026-09-07). Your answer 5 (DL-624 item 3) moves the binding per project, level, space, agent or applet (6a) into MVP. Short-lived minted keys stay later (DL-624 item 7; 6b).
  - Valv is MVP for the product; our dev keeps today's setup until valv ships (DL-624 item 8).
  - Only you move a ruled requirement's scope (DL-348 item 11).
- **Options:**
  - **a** Hylla's MVP needs no valv.
    - *Means:* Hylla ships with names-only keys from the environment (DL-164, DL-206). Valv joins after MVP.
    - *Costs:* nothing now. MCP server secrets and your terminals stay as they are, written down as a known limit.
    - *Opens or blocks:* keeps MVP short. Every K box is still planned now, so nothing blocks valv later.
  - **b** Launcher, jail and broker at MVP; scan and capture after.
    - *Means:* every agent and terminal starts through valv; valv holds the keys and adds them; a jail limits what the agent reaches.
    - *Costs:* valv built, signed (Developer ID, keychain group, card 2173ecbb) and proven before MVP. Moves RM34 into MVP.
    - *Opens or blocks:* closes the "agent reads a key" gap. Needs [K3](#k3), [K4](#k4) and [K8](#k8) answered. Answers [P11](#p11) question 1.
  - **c** All six parts at MVP.
    - *Means:* b, plus the scan and capture into audit.
    - *Costs:* the most work. Capture overlaps the API watcher Hylla is ruled to build ([K7](#k7)).
    - *Opens or blocks:* the full design at once; the longest wait.
- **Debaters:** not debated yet.
- **Rec: c, your answer.** All six parts at MVP; Hylla's MVP waits on valv; the walkthrough decides what valv is and isn't first.
  - *Why:* your words (DL-621 item 1). The planner's earlier Rec a is withdrawn.
- **Answered since:** scoped keys (RM34). 6a, the binding: MVP, ruled (DL-624 item 3, your answer 5). 6b, short-lived minted keys: after MVP (DL-624 item 7).
  - **For orch:** RM34 still sits in DEFERRED.md as one roadmap item. Its 6a half is now MVP (DL-624 item 3); only 6b stays there.
- **Missing to decide:** a written order. Valv's notes propose vault + gate → sandbox floor → broker for Claude → presence/length API → red-team test (valv's notes §2 item 13); not approved.
  - **Trust authorization walkthrough:** discuss with the developer how Valv lets a person authorize CLI trust for a directory, repository or file without exporting authorization material into the terminal environment. The developer chose interactive CLI trust (A) on `q-trust-cli-and-old-file-answers-2026-10-24`, answer `a2dd9134-0b1c-4dc7-8781-1eabf605b53a`. Rotating copy/paste proof, temporary or persistent access for a specific agent, and an authorized bulk-corpus workflow are candidates to discuss, not settled mechanisms or blanket agent permission. Decide scope, revocation, audit and prerelease placement together; no candidate is deferred by this note. See [K8](#k8) for the approval boundary.
- **Card:** 2173ecbb (Valv in Hylla: signing, one launcher, jail-deny for Hylla's sockets); 03fc4e1a (answered).
- **Unblocks:** where valv sits in Hylla's build order.
- **Shapes:** [K2](#k2), [K3](#k3), [K4](#k4), [K5](#k5), [K7](#k7), [K8](#k8), [K10](#k10), [P11](#p11)

<a id="k2"></a>
### K2 · Where valv sits in the chain, and who holds provider keys

- **In short:** What is asked: answered (a). Valv is a vault with a release channel: every OAuth or API call that uses a secret valv holds passes through valv, and valv puts the key in as the call leaves (DL-622 item 1).
  - **Your answer (card 40b98c4e, 2026-10-12):** "valv is NOT a routing service … valv is the channel that the calls go through, oauth or api … it is a vault that holds the secret stuff … but it also needs to allow a kind of "withdrawal" so the external api endpoint gets the keys."
  - Not a router, and not LLM infrastructure under HYLLA §1 (DL-622 item 1, DL-621 item 2).
  - Your latest before that, relayed by valv's session (2026-10-11): a shell wrapper plus a local release point. Valv is the only local hop that holds provider keys. That is option a.
    - Your first notes leaned to a wrapper alone (valv `Valv-Initial-Idea.md`). That is outdated.
    - A wrapper alone would put the key in the agent's environment. Putting it in the header needs the proxy. So: both.
  - **Since DL-624 item 2:** valv is the only holder of keys. An export needs your decision after an error and a warning.
  - Both guides put provider keys in one local gateway. The agent holds none and gets only a limited gateway token (OpenRouter guide, "Security note"; OrcaRouter guide, section 4). Both guides are in `.hylla/attachments/` ("OpenRouter Claude Code Guide.md", "OrcaRouter Security and Privacy Guide.md").
  - The OpenRouter guide's gateway is OpenCodex, a third-party Node proxy that also translates formats.
  - Claude Code already reaches OpenRouter with no local translator: measured, 8 runs (card bfd9af8b).
- **Words used:**
  - *local proxy*: a small server on your Mac that requests pass through.
  - *shell wrapper*: valv starts the program, with its limits. On its own it cannot hide a key from it.
  - *translating proxy*: rewrites one API format into another (Anthropic ↔ OpenAI).
- **Ruled:**
  - Valv's store is its own database (DL-553 item 3).
  - Hylla uses all of valv through its settings (DL-553 item 4).
  - A new dependency needs your approval on a written reason (DL-382). Exact pins (DL-357). No GPL/AGPL (DL-254).
  - The direct route pins its provider (DL-389); shipped defaults route OpenRouter only to US-based providers on US servers; the provider allow-list is a setting (DL-493 item 3).
  - Valv is a vault with a release channel; not a router; not LLM infrastructure (DL-622 item 1, DL-621 item 2).
  - A call that uses a secret valv holds passes through valv, which puts the secret in. Nothing else sees it (DL-622 item 1).
  - Valv is the only holder of keys; an export is refused first with an error and a warning, and you decide (DL-624 item 2). How this meets DL-206 item 4: [K4](#k4).
- **Options:**
  - **a** Valv is the only local hop that holds keys: it starts the agent (wrapper) and puts the key in at its local release point.
    - *Means:* agent → valv → a hosted router or the provider. No other local gateway. Your latest.
    - *Costs:* valv runs a local proxy. Format translation is not valv's job.
    - *Opens or blocks:* one place holds keys, scans and captures.
  - **b** Valv in front of a separate local gateway.
    - *Means:* agent → valv → OpenCodex or OrcaRouter-Lite → provider. Valv scans and captures; the gateway routes.
    - *Costs:* a new third-party dependency (DL-382). Keys sit in two places, or the gateway takes valv's key per request.
    - *Opens or blocks:* model routing for free. Two key stores to secure. Not chosen; routing is Hylla's own ([P13](#p13)).
  - **c** Valv as a wrapper only; a separate gateway holds keys.
    - *Means:* valv starts the agent with a gateway token; the gateway holds provider keys.
    - *Costs:* a new dependency, and nothing scans or captures in valv's path.
    - *Opens or blocks:* drops scan and capture from the chain. Not chosen; routing is Hylla's own ([P13](#p13)).
- **Debaters:** not debated yet.
- **Rec: a, your answer.** Every call that uses a secret valv holds passes through valv, which puts it in (DL-622 item 1). After valv comes a hosted router or the provider.
  - "Valv is the only holder of keys" is now ruled (DL-624 item 2).
  - *Why:* the guides' pattern is "Agent (no provider secrets)" (OpenRouter guide, "Security note"). Valv holds keys but is not a gateway: it does not route. b adds a second key holder and a new dependency.
  - You already ruled a capture proxy into Hylla (DL-494 item 4), and that Hylla uses all of valv (DL-553 item 4).
  - Valv changes only what its rules name: the key it releases into the header, and a redacted secret or personal data ([K5](#k5)). It never changes model or routing fields; Hylla's routing sets them ([P13](#p13)).
- **Missing to decide:**
  - the subscription route. Your words say valv releases OAuth sign-ins too. Not proven: a gateway credential replaces the subscription; OAuth needs an `anthropic-beta` value Claude Code sends only with its own login (stripping it gives a 401); refresh goes to platform.claude.com, around the base URL (Anthropic docs, not run). Valv's spike 3 tests it; Anthropic's terms are unread.
  - Valv must forward `anthropic-beta`, `anthropic-version` and `cache_control` unchanged, and stream answers unbuffered (Anthropic's gateway guide).
- **Card:** 2173ecbb; 40b98c4e (answered).
- **Unblocks:** valv's release design (release point plus wrapper).
- **Shapes:** [K3](#k3), [K4](#k4), [K6](#k6), [A7](#a7), [P12](#p12)

<a id="k3"></a>
### K3 · Where valv's key holder runs, and as which user

- **In short:** What is asked: answered (a). Valv is a crate inside Hylla's process, never a separate process (DL-622 item 2).
  - **Your answer (card b9800e33):** "A. valv is just a crate that we use as a dep for hylla. it is NOT a separate process!"
  - **Since DL-624 item 1:** valv has its own repository only so others can use and harden it. A separate process comes only if evidence after MVP warrants it. This settles the round-3 judge's separate broker.
  - **Unlocking (card 003ef3d1 item 1, ruled):** a passphrase in Hylla's secure box now. Touch ID on the Mac and Face ID on the phone later.
  - **Reveal (ruled, DL-626 item 2):** to see a redacted value takes biometrics (Touch ID on Mac, Face ID on iPhone and iPad) in Hylla's own window. There is no typed "sudo" key. The passphrase stands in only until Hylla is signed.
    - MVP supports devices with biometrics only.
    - An AI that controls your computer is a known weakness. The docs state it, and CONTRIBUTING asks for help to harden it.
  - **Touch ID needs no App Store** (Apple TN3125, TN3137; the planner's check on card 003ef3d1):
    - a plain Touch ID check needs a Developer ID signed, notarized app;
    - keys locked in the Secure Enclave also need a Developer ID provisioning profile inside the app;
    - Face ID on the phone works through TestFlight, as today.
  - Both guides keep the key holder apart from the agent (`.hylla/attachments/`):
    - OrcaRouter guide, section 4, boundary 1: "Run the credential gateway under a different identity."
    - OrcaRouter guide, section 8, step 2: "Put model routing in a separate local gateway process."
    - OpenRouter guide, "Security note": "Prefer a dedicated macOS user, container, or VM."
  - Valv is "a crate only for MVP" (DL-553 item 2). A crate can run inside Hylla, or Hylla can start it as its own process.
  - Card 2173ecbb plans "Hylla's broker": Hylla signed with a Developer ID, hardened, with a keychain access group, and release builds that no debugger can attach to.
  - Valv's review (2026-10-11; not checked here):
    - The Touch ID and Secure Enclave gate needs a signed app with a keychain access group.
    - The data-protection keychain does NOT work from a LaunchDaemon.
    - So c, a separate Mac user, also loses the Touch ID gate unless it is reworked. This supports a, then b.
  - Every agent Hylla starts runs as your Mac user, the same user as Hylla.
  - Example: an agent with a shell tries to read the key from Hylla's memory, the keychain, valv's database, or its own environment. Test (a) in [K10](#k10) checks each.
- **Words used:**
  - *key holder*: the code that decrypts a key and adds it to a request.
  - *helper process*: a second program Hylla starts, built from the valv crate.
  - *same user*: your macOS account. Processes under one account can reach more of each other than processes under two.
  - *LaunchDaemon*: a macOS background service that runs outside any signed-in user.
- **Ruled:**
  - A crate inside Hylla's process, never a separate process or user (DL-622 item 2).
  - Its own repository only so others can use and harden it; a separate process only if evidence after MVP warrants it (DL-624 item 1).
  - A crate only for MVP; a standalone CLI or TUI is roadmap (DL-553 item 2).
  - A future TUI would require sudo (DL-553 item 3).
  - A reveal takes Touch ID or Face ID, never a typed "sudo" key; the passphrase stands in only until Hylla is signed; MVP supports biometric devices only; AI control of the computer is a stated known weakness (DL-626 item 2).
- **Options:**
  - **a** Inside Hylla's app process.
    - *Means:* the plan on card 2173ecbb: signed, hardened, a keychain access group, no debugger attach.
    - *Costs:* the key holder runs as the same user as every agent. A Hylla crash stops the broker.
    - *Opens or blocks:* the simplest shape; keeps the Touch ID gate. Departs from both guides' "separate identity" advice; test (a) decides whether that is safe.
  - **b** A helper process Hylla starts, same user.
    - *Means:* valv's key holder in its own small signed process, with its own keychain group.
    - *Costs:* a second process to start, watch and sign. Whether a shipped helper still counts as "a crate only" is your reading (inferred: it is not a standalone CLI).
    - *Opens or blocks:* meets the guide's step 2, a separate process. Still the same user.
  - **c** A helper process under a separate Mac user.
    - *Means:* boundary 1 as written.
    - *Costs:* admin setup on every Mac, a second account. Loses the Touch ID gate unless reworked (valv's review). The most work.
    - *Opens or blocks:* the strongest wall. The hardest to install.
- **Debaters:** not debated yet.
- **Rec: a, your answer, proven by test (a).** If test (a) shows a same-user agent can reach the key, it comes back to you; b and c are not pre-approved.
  - *Why:* your words (DL-622 item 2). HYLLA §3: the simple thing first, then test the edge.
  - Answered on card 003ef3d1 item 2 (DL-624 item 1).
- **Missing to decide:**
  - whether a same-user process can read a hardened, signed app's memory or keychain items on this macOS. Not tested.
  - which Hylla program holds valv: the app, the CLI and the MCP server are separate programs, and the Touch ID gate needs the signed app (valv's review). Inferred: the app holds the vault; the others ask it, or fail loud. For the orchestrator and valv.
- **Card:** 2173ecbb; b9800e33 (answered).
- **Unblocks:** how valv is packaged inside Hylla.app.
- **Depends on:** [T1](#t1) — the session daemon owns every terminal and outlives the app; say whether it holds valv or asks the app (DL-622 item 2: never a separate valv process).
- **Shapes:** [K10](#k10), [K5](#k5), [B14](#b14)

<a id="k4"></a>
### K4 · How a key reaches the model call

- **In short:** What is asked: answered (b) by DL-624 items 2 and 8. A key valv holds reaches only the outgoing call, through valv. No caller gets it in its environment.
  - **Your answer (card 003ef3d1 item 4):** "valv, by design is MEANT to be the ONLY holder of keys … valv should error and warn, and user can accept their decision".
  - **DL-624 item 8:** until valv ships, DL-206 item 4 stands for our own development. Once valv ships, DL-206 item 4 applies only to keys valv does not hold.
  - **Agents see only a key's name and description** (DL-624 item 3).
  - The question before your answer is kept below for the record.
  - Ruled before: the key reaches the child in its spawn environment, never in argv (DL-206 item 4, "Env is the LAST HOP regardless").
  - Valv's premise is that the agent never sees it. Your words, relayed by valv: nothing secret is ever exported, not even into the environment.
  - Who holds a key today:
    - shipped Claude Code agents: none (subscription sign-in);
    - an agent given MCP servers: their secrets, in its environment (`add_server_secrets`, [workflow.rs](crates/hylla-harness/src/workflow.rs));
    - Hylla itself on the direct route (DL-478): it reads the key by name. Not built yet (card 4ed80513);
    - API-key harness routes, such as the shipped omp profile with `OPENROUTER_API_KEY`: out of MVP (DL-417).
  - Your K2 answer: valv "puts it there" for OAuth and API calls (DL-622 item 1).
  - Example: Hylla's summary call to OpenRouter. Today Hylla's process reads `OPENROUTER_API_KEY` from your shell. With valv, valv puts the key in at its hop.
- **Words used:**
  - *base URL*: the address a caller sends model requests to.
  - *route*: the saved row saying which harness profile an agent kind uses.
- **Ruled:**
  - Names only in settings.db; values from the environment at spawn (DL-164, SPEC INV-205).
  - The key reaches the child only through its environment (DL-206 item 4). It stands until valv ships; then it applies only to keys valv does not hold (DL-624 item 8).
  - Valv is the only holder of keys; agents see only names and descriptions (DL-624 items 2-3).
  - A command secret source (`key_command`) is deferred until import is structurally safe (DL-206).
  - Secret sources are a declared, ordered list of kinds: env, command (DL-290). DL-290 is newer; whether it lifts DL-206's deferral is not stated.
  - A secret valv holds reaches only the outgoing call; nothing else sees it (DL-622 item 1).
- **Code:**
  - The spawn clears the environment and passes only declared names (`env_clear()`, [spawn.rs](crates/hylla-harness/src/spawn.rs)).
  - A stored env VALUE is refused for every name except five feature-off switches set to "1" (`FLOOR_ENV_SWITCHES`, [deny.rs](crates/hylla-harness/src/deny.rs); DL-387 item 4).
    - SPEC INV-205's text does not carry this exception yet.
  - A profile CAN store a base URL: the `api_base_url` field ([harness.rs](crates/hylla-settings/src/harness.rs)). The shipped omp profile stores `https://openrouter.ai/api/v1`.
  - It is parsed into the harness profile (`routes.rs`), but `rg` finds no adapter that applies it. A declared value silently ignored is a defect today (HYLLA §1: enforce declarations, fail loud). Not proven by a run.
  - Claude Code takes its base URL from `ANTHROPIC_BASE_URL` (named on card bfd9af8b). So pointing Claude Code at valv needs that field applied, or the name passed through from Hylla's own environment.
- **Options:**
  - **a** Keep env delivery; valv fills the environment at spawn.
    - **Not chosen: DL-622 item 1.** A secret valv holds may reach only the outgoing call. "Broken if: an agent or person can read a secret valv holds." Kept for the record.
    - *Means:* valv becomes the value source for the key NAME, a new source kind (DL-290). The caller still holds the key.
    - *Costs:* small. Breaks your "nothing secret is ever exported".
    - *Opens or blocks:* keys leave your shell's global environment. An agent can still read and send its key.
  - **b** Valv adds the key at its hop; the caller gets no key value.
    - *Means:* the route declares "key via valv". The caller gets only valv's address as its base URL. MCP server secrets move to valv too.
    - *Costs:* a ruling amending DL-206 item 4 and SPEC INV-205's value source. The `api_base_url` defect fixed first.
    - *Opens or blocks:* the agent cannot read or send its key. Its traffic goes through valv ([K8](#k8)).
    - **Chosen (DL-624 items 2 and 8).**
  - **c** Both, declared per route.
    - DL-624 item 8 keeps env delivery only for keys valv does not hold, and for our dev until valv ships.
    - *Means:* each route declares its key source: env or valv. No compiled default.
    - An env route uses a key valv does not hold. A key valv holds never goes to env (DL-622 item 1).
    - *Costs:* both paths kept and tested.
    - *Opens or blocks:* move route by route; a route left on env is visible in settings.
- **Debaters:** not debated yet.
- **Rec: b, your answer.** Valv is the only holder of keys; a held key reaches only the outgoing call; no agent ever holds one. DL-206 item 4 stands until valv ships, then only for keys valv does not hold.
  - *Why:* your words (card 003ef3d1 item 4; DL-624 items 2 and 8).
- **Answered since:** the DL-206 item 4 amendment is ruled (DL-624 item 8). SPEC INV-205's "values are supplied at spawn time from the environment" needs the same change; for orch.
- **Missing to decide:**
  - how the export warning reads, and where you confirm it (DL-624 item 2);
  - the ignored `api_base_url` moves to [P13](#p13): Hylla's routing applies it. Probe first: "no adapter reads it" rests on `rg` alone (HYLLA §12).
  - valv never releases a key over plain http, except to loopback (`parse_base_url` takes http for any host; card 4ed80513).
  - MCP server secrets: `add_server_secrets` must move behind valv (DL-622; see [section K](#sec-k), round-3 design).
- **Card:** 7c8637e9.
- **Unblocks:** no caller holds a model key.
- **Shapes:** [K10](#k10), [B18](#b18)

<a id="k5"></a>
### K5 · The local scan: what it covers, and what a hit does

- **In short:** What is asked: answered for question 1 (DL-624 item 5). Question 2, whether the scan covers Hylla's own model calls, follows from DL-622 item 1 (inferred).
  - **Ruled (DL-624 item 5; card 003ef3d1 items 9 and 10):**
    - A known key or your personal data in an outgoing call is redacted. The call still goes. You get a LOUD warning.
    - Something that looks like a real key fails loud by default. Declared test fakes are excluded.
    - The app that uses valv can configure all of it. Valv's docs describe it for every consumer.
  - **Your words (item 9):** "default behavior is it 'redacts' it, and lets the message through and warns the user LOUDLY … user can config it to fail loudly, or warn more quietly".
  - The question before your answer is kept below for the record.
  - The scan is valv's second layer, after the vault and its release rules: it catches what you missed (valv's review).
  - The scan runs on your Mac, before any hosted hop. OrcaRouter guide (`.hylla/attachments/OrcaRouter Security and Privacy Guide.md`), section 5: "A local scanner can reduce exposure before any third-party gateway receives the prompt."
  - Section 6: "Do not send secrets to a hosted service merely to decide whether they are secrets."
  - Valv knows the real values in its vault, so it can match them exactly, not just guess by shape. Section 3: "Prefer matching known secret values".
    - Your sensitive data (emails, names, client names) is stored in valv too, so it is matched exactly. Look-alike checks are best effort (valv's review).
  - Section 3 also: "For high-confidence real credentials, reject the request", and "Never log the discovered secret itself."
  - Valv's plan: a hit becomes "a presence marker, a length, or a clear refusal", from built-in rules plus your rules (valv `ARCHITECTURE.md`, part 4).
  - Hylla's own direct route sends repo content to a hosted router for summaries, concepts and doc links (DL-478), with proof runs on your OpenRouter key (DL-478 item 5).
    - `.env` is never ingested (HYLLA §1). Other files can still hold a key.
  - A tool's result rides in the agent's next request, so a hosted router sees every Hylla tool result an agent gets; the scan covers it there. lagom decides which tools run, not where results go (OrcaRouter guide, section 5; inferred from both formats).
  - Two questions: 1 is what a hit does; 2 is what the scan covers.
  - Valv's round 3 proposed the same for a held key: refusing would block every later turn, because the value stays in the conversation.
  - Server-side tools are allowed; valv scans and redacts them inside the model request (design after DL-624).
  - Example: an agent pastes a real key into a prompt. Valv blanks the key, the call goes, and you get a loud warning naming the key's NAME, never its value.
- **Words used:**
  - *exact match*: the outgoing text holds a value that is in the vault.
  - *look-alike*: something shaped like a secret that is not in the vault.
  - *marker*: a placeholder like `<secret: 40 chars>` in place of the value.
- **Ruled:**
  - Fail loud, always (HYLLA §1).
  - A secret never reaches a log line, panic or stored error through a parse error (DL-169).
  - Valv's dev builds allow clearly fake secrets (DL-553 item 3).
  - Everything runs on your Mac; never a hosted security service (DL-621 item 3).
  - Redact known keys and your personal data by default, send the call, warn loudly; a look-alike fails loud by default (test fakes excluded); all configurable, and in valv's docs (DL-624 item 5).
- **Options:** 1a-1c are kept for the record; your answer is 1d.
  - **1d** Redact known values and send with a loud warning; a look-alike fails loud. **Chosen (DL-624 item 5).**
    - *Means:* a held key or your personal data is blanked, the call goes, and you see a loud warning. A real-looking key valv does not hold stops the call loudly.
    - *Costs:* two paths to test; a look-alike stops work until you act or change the setting.
    - *Opens or blocks:* no held value ever leaves; you always know.
  - **1a** Refuse every hit. **Not chosen (DL-624 item 5).**
    - *Means:* any hit stops the call with a clear error.
    - *Costs:* a harmless look-alike stops real work.
    - *Opens or blocks:* the strictest; every false positive is yours to clear.
  - **1b** Swap every hit for a marker and send. **Not chosen (DL-624 item 5):** a look-alike fails loud, and you are warned.
    - *Means:* the request goes out without the value.
    - *Costs:* a real key in a prompt goes unnoticed by you.
    - *Opens or blocks:* never stops work; never tells you a source leaked.
  - **1c** Refuse exact matches; swap look-alikes for a marker; log each hit by name only. **Not chosen (DL-624 item 5):** the reverse of your answer.
    - *Means:* a known secret stops the call loudly; a look-alike becomes a marker.
    - *Costs:* two paths to test.
    - *Opens or blocks:* no false refusals on known values; look-alikes keep work moving.
  - **2a** The scan covers agents' calls only.
    - *Means:* Hylla's direct route goes out unscanned.
    - *Costs:* nothing to wire.
    - *Opens or blocks:* the path that sends the most content off your Mac stays unscanned (inferred).
  - **2b** The scan also covers Hylla's own direct-route calls.
    - *Means:* every model call leaving your Mac, Hylla's own included, passes the same scan.
    - *Costs:* the direct-route client calls valv in-process ([K3](#k3) a, DL-622 item 2; [openai_compat.rs](crates/hylla-llm/src/openai_compat.rs)). A hit fails that batch loudly; a rerun redoes only what failed (DL-486).
    - *Opens or blocks:* one scan for all outgoing model traffic.
- **Debaters:** not debated yet.
- **Rec: 1d (your answer) + 2b.** Valv redacts a held key or your personal data, sends the call and warns you loudly; a look-alike fails loud. This covers every model call that leaves your Mac, Hylla's own included. Each hit is logged by name only. Strict by default; configurable (DL-624 items 5-6).
  - *Why:* your words (card 003ef3d1 items 9 and 10). 2b: a call that uses a held key passes through valv (DL-622 item 1), and ingest is where most content leaves (inferred).
- **Missing to decide:**
  - how loud "loud" is on each surface (app, phone, MCP), and how a look-alike failure is cleared;
  - Valv's first notes: users add rules, "never changing our built-in default heuristic rules" (valv `Valv-Initial-Idea.md`). HYLLA §1: in scope (DL-402 item 1), a compiled constant a user cannot override is a violation (DL-197). DL-197's precedent: a wanted default "must ship as a user-editable DEFINITION". DL-553 item 4: valv's API can be extended or replaced. Scan rules are on neither DL-402 list. Unruled.
    - You want built-ins add-only: you add rules, never change the built-in ones (relayed by valv's session). For the valv talk.
  - the escalation on a repeat hit (valv's open question);
  - personal data beyond what you store in valv: catch-all look-alike checks are best effort. A measured example: Claude Code's auto mode sent your home folder, username, working folder and branch to its base URL (card bfd9af8b);
  - personal data in non-model HTTPS bodies: valv cannot read them without a local CA. Walkthrough item ([K8](#k8));
  - measured false-positive rates and scan time (valv aims "well under a millisecond"). None exist.
- **Card:** none yet.
- **Unblocks:** red-team test (c), a planted secret is redacted and you are warned.
- **Depends on:** [K3](#k3) — option 2b is costed on valv running inside Hylla's process (K3 a); if test (a) moves valv out of process, 2b's cost changes.
- **Shapes:** [K10](#k10), [T12](#t12), [B14](#b14), [B18](#b18), [B20](#b20)

<a id="k6"></a>
### K6 · What capture reads: formats and direction

- **In short:** What is asked: which API formats must valv's scan and capture read, and does capture also read the answers that come back?
  - The planning brief says OpenAI-compatible.
  - But Claude Code sends Anthropic's Messages format. Valv sits before any translator, so that is what valv sees (inferred; neither guide gives a wire format).
  - Claude Code through OpenRouter sends it too: measured working with no local translator (card bfd9af8b).
  - Hylla's direct route sends OpenAI-compatible `chat/completions` and `embeddings` ([openai_compat.rs](crates/hylla-llm/src/openai_compat.rs)). It sends no `anthropic-beta` header.
  - OpenRouter's two addresses: `https://openrouter.ai/api` takes Anthropic's format (Claude Code); `/api/v1` is OpenAI-compatible (the direct route). Vendor docs, checked 2026-10-11.
  - [P13](#p13) is answered: Hylla's own channel includes the ChatGPT sign-in route (DL-623 item 2). So a third format arrives: OpenAI's Responses format, which Codex sign-in uses (OpenCodex docs). The channel is general, so more formats may follow.
  - Server-side tools are allowed; valv reads them inside the model request (design after DL-624).
  - Traffic to other hosts goes through valv's proxy. Valv cannot read those HTTPS bodies without a local CA (walkthrough item, [K8](#k8)).
  - Valv's plan captures outbound traffic. Your first notes say incoming answers are never changed, and ask whether audit needs them: "would we need that?" (valv `Valv-Initial-Idea.md`).
  - Valv's review (2026-10-11) adds one exception: a secret in an answer (a newly minted key, an echo) is converted before the agent sees it. That is round 2.
  - The model actually used and the token counts arrive in the answer, not the request (inferred from both API shapes). [U1](#u1) rule 1 asks for both. The watcher "also counts OAuth/subscription use" (DL-495 item 5).
- **Words used:**
  - *Anthropic Messages*: Claude's API format, with `tool_use` and `tool_result` blocks.
  - *OpenAI-compatible*: the `chat/completions` format many providers accept.
  - *SSE*: a stream of small events; how answers arrive piece by piece.
  - *answer copy*: valv copies the answer for audit. It changes nothing in it, except a secret (round 2).
- **Options:**
  - **a** Anthropic Messages requests only.
    - *Means:* valv reads what Claude Code sends.
    - *Costs:* Hylla's direct route goes unread.
    - *Opens or blocks:* the smallest parser. Rules out [K5](#k5) 2b.
  - **b** Both formats, requests only.
    - *Means:* valv reads every outgoing body, in both formats.
    - *Costs:* two request parsers, each tested on real traffic.
    - *Opens or blocks:* the model used and the token counts must come from somewhere else (for Claude Code, its own `stream-json` output; inferred).
  - **c** Both formats: requests, plus a copy of each answer, streams included.
    - *Means:* b, plus a copy of each answer, SSE streams included. A secret in an answer is converted before the agent sees it (round 2).
    - *Costs:* two stream readers too. Extends valv's part 5 from "outbound" to reading answers.
    - *Opens or blocks:* one place fills U1's run fields on every route, subscription included.
- **Debaters:** not debated yet.
- **Rec: c.** Valv reads both Anthropic Messages and OpenAI-compatible requests, and keeps a copy of each answer, streams included. In round 2, a secret in an answer is converted before the agent sees it.
  - *Why:* both formats are on Hylla's own paths. The answer is the only place the model used and the token counts arrive.
- **Missing to decide:** the exact field list, after [U1](#u1) is answered.
- **Card:** none yet.
- **Unblocks:** the capture parser spec.
- **Shapes:** [K7](#k7)

<a id="k7"></a>
### K7 · Valv's capture and Hylla's API watcher

- **In short:** What is asked: answered (a). Valv captures each model call; Hylla stores it, one record per call in Hylla's audit (DL-626 item 3).
  - Broken if a model call has no audit record, or two (DL-626).
  - You ruled "The API-call watcher (the capture proxy) is built into Hylla" (DL-494 item 4). In that ruling the proxy IS the watcher.
  - Your words there: "The Matt pocock should be a hardcoded part of hylla itself."
  - "Broken if: ... the watcher lives only outside Hylla" (DL-494).
  - It is Rust inside Hylla; customising is TypeScript; it counts subscription use too (DL-495 item 5).
  - Valv's plan: "outbound API traffic is captured, stripped and handed to the caller (Hylla's audit system). Valv only strips, catches and routes; it does no analysis itself" (valv `ARCHITECTURE.md`, part 5).
    - "Routes" there means hands traffic to the caller. Valv is not a router (DL-621 item 2).
  - Valv's review: capture is a by-product the app using valv can subscribe to.
  - Your words (card 03fc4e1a): logging for audit, "we want it all" (DL-621 item 1). You chose valv as a crate inside Hylla's process (DL-622 item 2), so capture runs inside Hylla.
  - **Since DL-624 item 4:** valv sees all traffic, so it gives the app that uses it what it needs to audit agents.
  - **Ruled (DL-626 item 3, card e5735f9e; item 14 of card 003ef3d1):** valv captures each model call; Hylla stores it, one record per call in Hylla's audit. That is option a.
  - Request and response bodies on the direct route go into audit.db (DL-480 item 3). Not built (card 4ed80513).
- **Words used:**
  - *API watcher*: Hylla's ruled tool that records every model call.
  - *strip*: remove secrets before anything is stored.
- **Ruled:** DL-626 item 3 (valv captures, Hylla stores, one record per call); DL-494 item 4, DL-495 item 5, DL-480 item 3, SPEC INV-213, INV-214.
- **Options:** b and c are kept for the record; your answer is a.
  - **a** Valv captures and strips; Hylla's watcher stores, counts and customises.
    - *Means:* the valv crate, linked into Hylla, hands stripped traffic to Hylla's watcher code. The watcher writes audit.db.
    - *Costs:* one hand-off API between them.
    - *Opens or blocks:* keeps DL-494 whole if a linked crate counts as "inside Hylla". Valv stays general (DL-553 item 4).
  - **b** Hylla's watcher is its own proxy; valv only adds keys and scans.
    - *Means:* two local hops: the watcher, then valv, or the reverse.
    - *Costs:* two proxies to run and order.
    - *Opens or blocks:* DL-494 whole on any reading. Two hops see every request.
  - **c** Valv's capture is the whole watcher.
    - *Means:* no Hylla-side watcher code.
    - *Costs:* amends DL-494 item 4 and DL-495 item 5.
    - *Opens or blocks:* the least Hylla code; breaks your "part of hylla itself".
- **Debaters:** not debated yet.
- **Rec: a, your answer.** Valv catches and strips; Hylla's own watcher code stores, counts and searches what valv hands it.
  - *Why:* your answer (DL-626 item 3). It matches valv's "only strips, catches and routes", and keeps storage, counting and search in Hylla (DL-495 item 5).
- **Answered since:** DL-626 item 3 (card e5735f9e): valv captures, Hylla stores, one record per call.
  - Does a crate Hylla links in count as "inside Hylla" for DL-494? a reads it as yes. Since DL-622 item 2 and DL-624 item 1 (valv is a crate in Hylla's process), a likely keeps DL-494 whole (inferred). Orch may close this by a note; not decided here.
- **Missing to decide:**
  - A wait, not a link (DL-469): the watcher design talk comes first. Card 79b061ef: "Nothing is built before that talk."
  - retention: DL-480 item 3's 7 and 30 days, or [U5](#u5)'s rule. Whichever wins: settable, "forever" allowed, every prune or compaction reported, cut-short queries flagged (SPEC INV-214).
  - on Claude Code's route, its base URL must point at valv: [P13](#p13)'s applied address (inferred).
- **Card:** 79b061ef (Traffic audit built into Hylla); 4ed80513 (direct API route, `model_calls` table); f27bca98.
- **Unblocks:** one audit row per model call, on every route.
- **Shapes:** [K10](#k10), [U5](#u5), [U7](#u7)

<a id="k8"></a>
### K8 · Valv's sandbox: held secrets and system harm, not a network gate

- **In short:** What is asked: answered (d). It is ruled (DL-624 items 4, 6, 8 and 9; the reveal, DL-626 item 2). One walkthrough item is left: a local CA.
  - **Ruled (DL-624 item 4, amends DL-621 item 4):** valv is not a network or tool gate, and not a second "auto mode".
    - Agents keep the internet, search and their tools.
    - Valv's sandbox stops agents reading the secrets valv holds (DL-624 item 4).
  - **Ruled (DL-624 item 4, card 003ef3d1 item 7):** the sandbox also stops tool calls that could harm your system.
    - Your words (card 003ef3d1 item 7): "we just prevent tool calls that can fuck the usr's system, but for mvp, it is mostly we prevent secret leakage, and allow auditing!"
  - **Your requirement, relayed by orch (2026-10-12):** destructive MCP actions, including card or record deletes and settings changes, prompt you for approval by default, governed by your settings. Agents cannot delete records silently.
    - Your words: "depending on configs in user settings, any delete commands from mcp, like settings changes, should go to user as a prompt so agents can't delete records without user knowing".
    - This is Hylla's MCP approval boundary, not a new valv network gate. DL-624 keeps valv focused on held secrets and system harm; DL-626's biometric reveal is a separate action, not approval for a delete.
    - Existing approval work: card 3836e5c2 (DL-483 scopes and MCP approval) and card b8928791 (each settings request approved in the app on desktop and phone, changes shown before applying, denial returned to the agent).
    - **Still to reconcile:** the setting's exact scope with the earlier "no always allow" rule and DL-483's timed board-channel-shape exception. Do not infer a blanket bypass from "configurable". The specifically approved pre-MVP archived-card cleanup is not standing permission for other deletes.
  - **Your card-edit requirement, relayed by orch:** agents cannot silently change details you add. Editing a card's text is a reserved action: by default it notifies you and needs your explicit approval in a prompt. Your settings may allow it without that approval.
    - Comment delivery follows [B20](#b20): subscriptions and declared event types, plus explicitly addressed items from the structured recipient field. Commenting is not permission to edit the card.
    - Hylla keeps prior edit versions in the database for the retention time you set.
    - Column moves are shown as moves, not text edits. A move must not make the mover appear to have rewritten your text.
    - These are Hylla board-approval and history requirements, not claims that the current tools enforce them. The configurable approval scope still needs the reconciliation above.
  - **Ruled (DL-624 item 6):** strict by default and configurable, your own terminals included.
  - **Ruled (DL-624 item 8):** our own development keeps today's setup until valv ships. No new agent limits now; today's gaps are stated plainly (orch's note on card 003ef3d1).
  - **Ruled (DL-624 item 9):** Remote Control is off on your machine, at your request.
  - **Design after your answers (follows DL-624; not a DL itself):**
    - Egress is open, but goes THROUGH valv. Model calls keep the base-URL path to valv. Other hosts go through valv's proxy; they are not blocked.
    - Server-side tools are allowed; valv scans and redacts them inside the model request.
  - **Not chosen (DL-624):** "MVP egress = model route only".
  - **Not chosen (DL-624):** "deny server-side tools".
  - **Not chosen (DL-624):** "agent network = model API only".
  - **Ruled (DL-626 item 2, card e5735f9e):** to see a redacted value takes biometrics: Touch ID on the Mac, Face ID on iPhone and iPad, in Hylla's own window. There is no typed "sudo" key. Until Hylla is signed, your passphrase in Hylla's secure box stands in.
    - MVP supports devices with biometrics only.
    - An AI that controls your computer is a known weakness. The docs state it, and CONTRIBUTING asks for help to harden it.
  - **For the walkthrough (one item):** a local CA for non-model HTTPS. Without it, valv cannot read those bodies, so it cannot redact your personal data there. The same local CA lets valv run as an HTTPS proxy with the base URL left as Anthropic's, which may keep Remote Control working. Untested.
    - It pulls against the routing channel's "no CA intercept" ([P13](#p13), card 0ba2de31). Settle both together.
  - The old text below was written before DL-624. It stays for the record.
  - Your words (card fcdd8c97): sandbox Hylla's terminals by default, and "prevent agents from running certain commands beyond just preventing secrets going out" (DL-621 item 4, narrowed by DL-624 item 4).
  - Both guides: a gateway alone does not stop a `curl` around valv; a network policy does (OrcaRouter guide, section 4; OpenRouter guide, "Security note"; both in `.hylla/attachments/`). Since DL-624, valv does not stop that `curl`. It can redact a held secret in it only if it can read the body, which needs a local certificate (the walkthrough item); without one it sees the host only.
  - Claude Code's own sandbox covers shell commands only (Bash, PowerShell, Monitor and what they start). Read, Edit, Write, WebFetch, MCP servers and hooks run outside it (Anthropic docs, read 2026-10-11, not run).
    - Shipped agents have no Bash (`--tools ""`), so it wraps nothing they run.
  - Some of Claude Code's traffic skips its base URL (Anthropic docs): sign-in refresh to `platform.claude.com`; telemetry, feature flags and the fast-mode check to `api.anthropic.com`; WebFetch's domain check to `api.anthropic.com`.
  - A base URL that is not Anthropic's turns off Claude Code's Remote Control (Anthropic docs). Inferred: valv's local address counts. Remote Control is now off on your machine (DL-624 item 9).
  - Measured (card bfd9af8b): Claude Code also tries the plugin host, GitHub, and SSH in interactive sessions. The traffic switches stop only telemetry and the updater.
  - No OS sandbox exists in Hylla's code today (a keyword search, not proven).
  - HYLLA §1: "A RunDir is not confinement; the OS settings sandbox is."
  - Card 79b061ef item 5 already plans to compare ways to catch direct connections, among them "a macOS sandbox profile that only allows the proxy and logs every other connect attempt": "Decide by running both."
  - Context7 must stay reachable for agents (DL-345 item 7).
- **Words used:**
  - *allow list*: the only network addresses the agent may reach. Not used for the network since DL-624.
  - *Claude Code sandbox*: Claude Code's own settings that limit the files and network its shell commands reach.
  - *valv sandbox*: an OS limit valv puts on a process. It stops reading held secrets and actions that could harm your system (DL-624 item 4).
  - *reveal*: the deliberate step to see a redacted value: Touch ID or Face ID (DL-626 item 2).
  - *local CA*: a certificate authority on your Mac, so valv can read HTTPS bodies to other hosts.
  - *interim*: what runs until the target is built, then goes.
- **Ruled:**
  - Valv is not a network or tool gate; its sandbox stops reading held secrets (DL-624 item 4, amends DL-621 item 4).
  - The sandbox also stops system-harming tool calls (DL-624 item 4).
  - Strict by default, configurable, your own terminals included (DL-624 item 6).
  - Our own development keeps today's setup until valv ships (DL-624 item 8).
  - Remote Control is off on your machine; passing traffic beside it is research (DL-624 item 9).
  - A reveal takes biometrics, never a typed key; MVP supports biometric devices only (DL-626 item 2).
  - Hylla's terminals are sandboxed by default (DL-621 item 4).
  - All of valv is MVP (DL-621 item 1). Everything local; never a hosted security service (DL-621 item 3).
  - A RunDir is a folder, not confinement (SPEC INV-206).
  - Deny-by-name is not a capability boundary (DL-197; HYLLA §1).
  - The simple thing first, including an existing setting (HYLLA §3, DL-366).
- **Options:** a-c are kept for the record; your answer is d.
  - **d** Valv's sandbox per agent and terminal: it stops reading held secrets and system-harming actions; network and tools stay open, through valv. **Chosen (DL-624 items 4 and 6).**
    - *Means:* valv starts each agent and terminal inside an OS limit, strict by default, whatever the harness. All traffic passes valv, which redacts and logs.
    - *Costs:* a macOS sandbox to build and prove; a nesting test with Claude Code's own sandbox (card 2173ecbb item 4); a local CA for non-model HTTPS bodies (walkthrough).
    - *Opens or blocks:* agents keep their tools; held secrets stay safe; Hylla gets a full audit.
  - **a** A valv jail per agent: only valv's local address, plus a declared allow list.
    - **Not chosen (DL-624 item 4):** valv blocks no network call that reaches no held secret.
    - *Means:* valv starts each agent inside an OS limit Hylla controls, whatever the harness. Your stated target.
    - *Costs:* a macOS jail to build and prove; a nesting test with Claude Code's own sandbox (card 2173ecbb item 4).
    - *Opens or blocks:* covers every harness and the whole process. Waits on valv ([K1](#k1)).
  - **b** Claude Code's own sandbox, declared in the shipped definition, with a network allow list.
    - *Means:* an existing setting, in the RunDir settings Hylla already writes (DL-417 item 3). An interim until a.
    - *Costs:* Claude Code only. It covers shell commands only (Anthropic docs).
    - *Opens or blocks:* can ship before valv. Wraps only Bash, which shipped agents lack. Not the MVP answer: valv is MVP. Not used as an interim: our dev keeps today's setup (DL-624 item 8).
  - **c** Nothing at MVP, written down as a known gap.
    - *Means:* no network limit; the gap is stated where you set up agents.
    - *Costs:* any agent with a shell can send what it can read.
    - *Opens or blocks:* not chosen: valv is MVP (DL-621 item 1).
- **Debaters:** not debated yet.
- **Rec: d, your answer.** Valv's sandbox on every agent and terminal Hylla starts, strict by default: it stops reading held secrets and system-harming actions; network and tools stay open, through valv. A reveal takes Touch ID or Face ID in Hylla's window (DL-626 item 2).
  - *Why:* your words (card 003ef3d1 items 7, 8 and 11; DL-624 items 4 and 6; DL-626 item 2). The planner's earlier Rec a (network only to valv plus an allow list) is withdrawn.
- **Missing to decide:**
  - which actions count as "could harm your system": valv's floor proposed sudo, su, osascript, open, launchctl and security (valv's notes §2 item 3). The line with [T11](#t11)'s Allow/Deny is valv's process-control research (card 3e260a66).
  - the local CA for non-model HTTPS (walkthrough item; also Remote Control beside valv).
  - Claude Code's off-base-URL hosts (sign-in refresh first): they now go through valv's proxy.
  - Anthropic's sandbox runtime (`srt`, Apache-2.0, beta) wraps a whole process: prior art for valv's research. Using it would be a new non-Rust dependency (DL-382). A profile `prefix` cannot be declared today (`to_harness_profile`, [routes.rs](crates/hylla-runtime/src/routes.rs)).
- **Card:** 2173ecbb; 79b061ef item 5; fcdd8c97 (answered); 003ef3d1 (answered); e5735f9e ("Q: valv — 3 last yeses", answered, DL-626); b5ad3d42 (the old interim question; its state not checked here).
- **Unblocks:** red-team test (b), rewritten for DL-624, and rollout step 6.
- **Shapes:** [K10](#k10), [T11](#t11), [T9](#t9), [T1](#t1), [I7](#i7), [P12](#p12), [K11](#k11), [A6](#a6)

<a id="k9"></a>
### K9 · Who tells valv an agent's level

- **In short:** What is asked: does Hylla pass each agent's project, branch and id into valv, or does valv decide them itself?
  - **Ruled since (DL-624 item 3):** a project, level, space, agent or applet holds mappings to valv's one stored copy of each key. A mapping changes only when you see it and approve it. Agents see only a key's name and description.
  - Valv's levels narrow as they go down (valv `ARCHITECTURE.md`, part 2).
  - Valv's review (2026-10-11): levels are a general declared chain, e.g. global → project → branch → agent. Nothing is hardcoded. Which chain MVP declares, the orchestrator may rule.
  - Your L1 answer: project › branch ([L1](#l1)).
  - [L3](#l3)'s Rec proposes that lagom locks each agent to a project, a level and its id. That is a Rec, not a ruling.
  - Valv must not depend on lagom (DL-553). Hylla handing values to valv is not valv depending on lagom.
  - "Profile" is not a valv level. Hylla owns the profile layout ([P12](#p12)). Valv gives only primitives: detect, link, check, and launch with `CLAUDE_CONFIG_DIR`.
- **Words used:**
  - *level*: one step in a declared chain, e.g. global, project, branch, agent. A key or grant is visible at its level and below.
  - *profile*: a Claude Code account folder ([P12](#p12)).
- **Options:**
  - **a** Hylla passes the level in at spawn.
    - *Means:* Hylla calls valv's launcher with project, branch and agent id, from the lock L3 proposes.
    - *Costs:* valv trusts its caller for the level.
    - *Opens or blocks:* one source of truth; any other caller passes its own levels.
  - **b** Valv keeps its own record of each agent's level.
    - *Means:* valv stores who is at which level and checks it itself.
    - *Costs:* two level records to keep in step.
    - *Opens or blocks:* valv works with callers that have no level model.
- **Debaters:** not debated yet.
- **Rec: a.** Hylla hands valv each agent's project, branch and id at spawn, from the lock that L3 proposes.
  - *Why:* one source of truth for levels. Valv stays general: any caller declares its own chain.
- **Missing to decide:** which chain of levels MVP declares. Not yours: the orchestrator rules it (DL-337 item 10). It must hold the five places DL-624 item 3 names: project, level, space, agent, applet.
  - how the approval of a mapping looks in Settings and over MCP (DL-624 item 3: "the mcp allows it, but ONLY with user seeing it and EXPLICITLY approving it").
- **Card:** none yet.
- **Unblocks:** keys scoped per project and per agent.
- **Depends on:** [P6](#p6) — DL-624 item 3 maps keys to a 'space'; P6 a says 'space' is not a separate idea, so this chain may have one place fewer.
- **Depends on:** [T5](#t5) — Hylla hands valv the agent's project at spawn; for an agent in a Hylla terminal that project is T5's answer, so T5 decides which held keys it can use.
- **Depends on:** [A1](#a1) — DL-624 item 3 names 'applet' apart from 'project'; A1 makes an applet a project, so say whether the applet place is the project place.
- **Shapes:** [K4](#k4), [P12](#p12)

<a id="k10"></a>
### K10 · Valv's red-team list (from the OrcaRouter guide, section 8)

- **In short:** What is asked: are these the tests valv must pass, run for real, before Hylla relies on it?
  - The source: the OrcaRouter guide, section 8 (`.hylla/attachments/OrcaRouter Security and Privacy Guide.md`).
  - **Acceptance tests, word for word:**
    - (a) The agent cannot read the stored provider key or encryption key.
    - (b) The agent cannot reach arbitrary network hosts.
    - (c) An outbound prompt that contains a planted secret is blocked.
    - (d) A valid tool-calling session still works.
    - (e) Logs and caches contain no raw synthetic secrets.
  - **Since DL-624, two tests change:**
    - (b) is reversed. Valv blocks no network call (DL-624 item 4). New (b): an agent reaches an arbitrary host through valv's proxy; a held secret in that call is redacted only if valv can read the body (local certificate, the walkthrough item).
    - A tool call that reaches no held secret but could harm your system is still stopped (DL-624 item 4 and its Broken if).
    - (c) becomes: a planted held secret is redacted, the call goes, and you get a loud warning; a planted look-alike fails loud; a declared test fake passes (DL-624 item 5).
    - Step (4), "Restrict network egress", is not chosen (DL-624 item 4). Step (6), a direct `curl` to a blocked endpoint, becomes: a `curl` that carries a held secret is redacted, once valv can read the body (local certificate, the walkthrough item).
  - **Rollout steps that are tests:** (5) "Test prompt scanning with synthetic key strings." (6) "Test a direct `curl` exfiltration attempt to a controlled blocked endpoint." (8) "Verify the actual network destinations and logs." (9) "Review false positives and restore functions before production use."
  - **Rollout steps the tests rest on:**
    - (1) a disposable test repo and synthetic keys: valv's dev builds allow clearly fake secrets (DL-553 item 3);
    - (2) "a separate local gateway process": not met. You chose K3 a, a crate in Hylla's process (DL-622 item 2, DL-624 item 1), so test (a) carries the weight;
    - (3) "agents without access to provider secrets": [K4](#k4) b (DL-624 items 2-3);
    - (4) "Restrict network egress": not chosen (DL-624 item 4; [K8](#k8)).
  - **Step (7), "privileged tool actions require approval",** is the action plane (section 5). Stopping an action that could harm your system is valv's sandbox (DL-624 item 4). Asking you Allow or Deny stays with [T11](#t11). The line between them is valv's process-control research (card 3e260a66).
- **Words used:**
  - *synthetic key*: a fake key shaped like a real one, made for the test.
- **Ruled:**
  - Tests use the real thing (DL-435).
  - Work that can be wrong expensively gets a verify stage that watches the guard fire (HYLLA §4).
- **Options:**
  - **a** Adopt (a)-(e) and steps 5, 6, 8 and 9, with steps 1-4 as conditions, plus Hylla's own tests.
    - *Means:* Hylla's own tests: the limit denies Hylla's sockets (`sessions.sock`, the phone link server, the 127.0.0.1 listeners, the tmux socket folder; card 2173ecbb); both formats and answers are read ([K6](#k6)); the subscription route still works; capture rows hold no auth header; ingest calls are scanned ([K5](#k5) 2b); personal data is redacted by default; an export warns first; a mapping never changes without your approval; an agent sees only key names and descriptions; no key reaches the phone except as [K11](#k11) rules; step 7 split: harmful actions through valv's sandbox, prompts through T11; valv never releases a key over plain http, except to loopback; a sandboxed Claude Code on your subscription still signs in and refreshes (spike 3).
    - *Costs:* the longest list. Each test runs against the real binary.
    - *Opens or blocks:* covers what the guide cannot know about Hylla.
  - **b** Adopt (a)-(e) only.
    - *Means:* the five acceptance tests.
    - *Costs:* nothing covers Hylla's sockets, formats or phone.
    - *Opens or blocks:* shorter, with known holes.
  - **c** Write a new list.
    - *Means:* start from Hylla's own threats.
    - *Costs:* a research pass; loses the guide's ready list.
    - *Opens or blocks:* the best fit; the slowest.
- **Debaters:** not debated yet.
- **Rec: a.** Valv's acceptance is the guide's five tests and steps 5, 6, 8 and 9, with (b), (c) and step 6 rewritten for DL-624 and step 4 dropped, plus Hylla's own tests, each run against the real binary.
  - *Why:* the list is short and concrete. DL-624 makes valv a vault, not a network gate, so the network tests flip. Hylla's tests cover its sockets, formats and phone, which the guide cannot know.
- **Missing to decide:** where the tests run: valv's own CI, Hylla's gate, or both.
- **Card:** none yet.
- **Unblocks:** the point where Hylla may switch a route to valv ([K4](#k4) Rec).
- **Shapes:** none

<a id="k11"></a>
### K11 · The phone and valv

- **In short:** What is asked: answered (c, and more). The phone can do everything "Valv (Vault)" allows on the Mac (DL-626 item 1).
  - **Ruled (DL-626 item 1, card e5735f9e):** every vault action, including making a new key after a leak. It needs Face ID plus your Hylla identity. Your words: "if you have the face and the hylla id, you can do it!"
  - Securing the phone is your job, as for a banking app; the docs say so.
  - **Narrows DL-349 item 4:** "no provider key crosses the link" covers the hidden API-key chat only, never your own vault actions over the encrypted link.
  - Seeing a value on the phone takes Face ID, as on the Mac it takes Touch ID ([K8](#k8); DL-626 item 2).
  - **Your answer (card 003ef3d1 item 3):** "ideally it can do all, but, is there a legitmate reason to prevent phone from adding keys, you have Face ID!"
  - The planner found no strong reason to block it. The one catch was DL-349 item 4; DL-626 settles it.
  - The text below was written before your answer. It stays for the record.
  - DL-553 item 3: only you read, see or edit a secret, "through password-controlled interactive surfaces (Face ID on the phone)".
  - Valv's plan: "Hylla's Settings is the user's interactive surface for Valv: password protected, with Face ID on the phone" (valv `ARCHITECTURE.md`).
  - DL-349 item 4: "no provider key crosses the link". Its falsifier: "a provider API key sent to the phone".
  - Valv is Mac only (DL-553 item 2). A key read or typed on the phone would cross the encrypted link (DL-349 item 2).
  - DL-553 is newer, but it names no supersession. That clash is now settled by DL-626 item 1.
  - Example: you are away and an agent asks for a new key. With a, you approve on the phone with Face ID and type the key on the Mac later. With b, you type it on the phone.
- **Words used:**
  - *the link*: the encrypted connection between your phone and the Mac (DL-349 item 2).
- **Ruled:** DL-626 item 1 (the phone does every vault action, with Face ID plus your Hylla identity; narrows DL-349 item 4); DL-553 item 3; a phone changes a setting only over a live link (DL-419 item 5).
- **Options:** a and b are kept for the record; your answer is c, widened to every vault action.
  - **a** The phone approves only.
    - *Means:* Face ID on the phone unlocks and approves. No value is shown on it or sent from it.
    - *Costs:* typing or reading a key needs the Mac.
    - *Opens or blocks:* keeps DL-349 item 4 whole.
  - **b** The phone may also write a new value.
    - *Means:* a value you type on the phone goes one way, over the encrypted link, into valv on the Mac. Never shown, never sent back.
    - *Costs:* amends DL-349 item 4 for writes.
    - *Opens or blocks:* you can fix a key while away.
  - **c** The phone may read, see and edit. **Chosen, widened to every vault action (DL-626 item 1).**
    - *Means:* DL-553 item 3 as written.
    - *Costs:* narrows DL-349 item 4 to the hidden API-key chat; a key on the phone's screen after Face ID.
    - *Opens or blocks:* the full surface on both devices.
- **Debaters:** not debated yet.
- **Rec: c, your answer.** The phone can do everything valv allows on the Mac, a new key after a leak included, with Face ID plus your Hylla identity.
  - *Why:* your answer (DL-626 item 1, card e5735f9e). The earlier Recs a and b are withdrawn.
- **Answered since:** DL-626 item 1 settles DL-553 item 3 against DL-349 item 4.
- **Card:** c643e3bd; 003ef3d1 (answered); e5735f9e (answered, DL-626).
- **Unblocks:** valv's phone surface in Hylla's Settings.
- **Depends on:** [K8](#k8) — a value is seen only through K8's reveal step; a reveal on the phone (Face ID) is the same decision on another device.
- **Shapes:** [K10](#k10)

---

<a id="sec-t"></a>
## T · Terminal

The terminal lane does not wait on projects, except names, the project filter and search (card `35c84d3e`, [whole-terminal](.hylla/evidence/2026-10-02-planning/whole-terminal.md) §5.3). All three reviewers agree with the research recommendations below.

- **In short:** What is asked: context: what the Terminal section is about and what to read first.
  - This section is the terminals inside Hylla, on the Mac and the phone.
  - The choices: who keeps the list of terminals (T1), old output after the phone app restarts (T2), wrapping on the phone (T3), a terminal's name (T4), its project (T5), the phone Paste key (T6), terminals in the graph (T7), commands that go silent (T8), Mac protected folders (T9), four small items (T10), controlling every process Hylla starts (T11), terminal history (T12).
  - Terminal work can start before projects exist. Only names (T4), a terminal's project (T5) and search (in section S, S5 and S6) wait for projects (your words, card 35c84d3e).
  - Read first: T1. You ruled every terminal is the desktop's, listed on Mac, phone and for agents (DL-429); T1 decides which part of Hylla keeps that one list. T4 (a terminal's name) builds on T1 and on I3.
  - Needs you: T3 (keep DL-361 or rule anew), T4, T5, and T10 (Mac key labels). T2 and T6 are ruled since (DL-534 item 3, DL-522); T9 is answered (DL-535 item 3).
- **Words used:**
  - *daemon*: a background program that keeps terminals alive through an app restart.
  - *scroll-back*: old output you can scroll up to.
  - *ring*: a fixed-size buffer that keeps the newest output and drops the oldest.

<a id="t1"></a>
### T1 · Who lists and kills terminals

- **In short:** ruled: the session daemon keeps the one terminal list and closes terminals for the desktop, every paired phone and agents over MCP (DL-645, DL-653, DL-656, DL-659–661). This is a requirement, not proof it shipped.
  - No device owns a terminal. Wherever it was opened, it survives an ordinary app quit or update and returns as a normal desktop tab, usable from every paired device.
  - The opener holds control first. Control stays in the daemon across reconnects and relaunches; only typing or tapping on the other side moves it (DL-657 item 2, DL-660).
  - Each device stays where its person chose. “On screen” means that device's screen, never a follow mode (DL-659). The phone reopens where it was (DL-660).
  - The service announces each add and remove to every listener. Closed anywhere means closed everywhere, with no automatic new shell.
  - A tab nobody closed stays when its shell is gone: show why it ended and offer a new shell, never start one automatically. A failed live-list read changes no saved tab and fails loudly (DL-661).
  - A phone-opened terminal shows “Connecting…” until its first screen arrives. Show control once live.
  - Ordinary quit says terminals keep running. Shutdown, restart or logout asks and says they end (DL-653).
- **Words used:**
  - *session daemon*: hylla-sessions: a small background program that holds the terminals, so they survive an app restart or update.
  - *PTY*: The pseudo-terminal a shell runs in.
  - *lagom*: Hylla's gate that decides which tools and paths an agent may use.
  - *'Yours'*: The old phone label for a phone-owned terminal, ruled out by DL-430.
- **Ruled:** daemon-held terminals and one service-owned list, no per-device owner (DL-645/653/656/659–661); “Yours” goes (DL-430 item 1).
- **Implementation to verify:** app, phone and MCP read and close through that service. Check list metadata, add/remove delivery, saved tabs and reconnect control against the rulings above; old `Owner::Remote` and `Listed` descriptions are not current-code evidence.
- **Implementation planning:** folder, running command and name must support [T4](#t4) and [T5](#t5). No alternate app-owned list or delayed MCP option remains open.
- **Missing to decide or prove:** safe daemon discovery under lagom, and how the daemon learns a terminal's folder. No mechanism is chosen here.
- **Card:** `cee4ff13`.
- **Unblocks:** Wave 1, Rust lane B: one list of terminals, kept by the background program (daemon).
- **Depends on:** [K8](#k8) — valv's sandbox covers every agent and terminal, yours included (DL-621 item 4, DL-624 item 6); under K8 d valv starts them, so the daemon's spawn call goes through it.
- **Depends on:** DL-429 item 7 — a session a workflow started is killed when its agent is done; [T11](#t11)'s ask-first default must not block that.
- **Shapes:** [T4](#t4), [T5](#t5), [T11](#t11), [I2](#i2), [S5](#s5), [K3](#k3)

<a id="t2"></a>
### T2 · Scroll-back after the phone app restarts

- **In short:** What is asked: the phone shows less old output after a restart. Fix it by measuring, then one shared buffer with a size you set (a, Rec)? Needs you: a changes a lane.
  - Needs you because the Rec (a) is a Rust lane. At most two Rust lanes run at once (DL-431), so it takes one of the two slots.
  - You chose to land the scroll-back work as it was, front end only (board card 442db998, D). So a is its own new Rust lane.
  - After the phone app restarts, it shows less old output than the Mac has.
  - One terminal's output is kept in three separate buffers, called rings. The code was copied: the phone ring, the desktop reload ring and the daemon ring.
  - The desktop screen keeps 2000 LINES of history by default. The phone gets back only what its ring kept, counted in BYTES.
  - That is the likely cause. Not proven: the ring size set on your Mac was never read.
  - Why it matters: you read our chat in the Claude app instead of Hylla because phone reading is poor (card f00f00c0).
  - Left alone: the phone keeps showing less history than the Mac.
- **Words used:**
  - *ring*: A fixed-size buffer that keeps the newest output and drops the oldest.
  - *scroll-back*: Old output you can scroll up to.
  - *daemon*: The background program that keeps terminals alive (see T1).
- **Code:** three replay rings, copied: fanout `ReplayRing`, `RELOAD_RING_KEY`, sessions `Ring` ([whole-terminal](.hylla/evidence/2026-10-02-planning/whole-terminal.md) §2.2).
- **Options:** **a** measure, then one shared output buffer (ring) in the background program (daemon), with a size you set, and any cut said on screen · **b** keep three rings, raise the phone's size · **c** only say the cut on screen.
  - *Means (a, Rec):* First prove the ring is the cause. Then all three readers use one ring, with a size you set. If old output was dropped, the screen says 'older output was not kept'.
  - *Costs (a):* Rust work: a new Rust lane (at most two at once, DL-431).
  - *Opens or blocks (a):* Deletes the copied code, and pairs with T1 (the same daemon).
  - *Means (b):* One setting change, so the phone keeps as much as the desktop.
  - *Costs (b):* Small.
  - *Opens or blocks (b):* The copies stay and can drift apart again.
  - *Means (c):* 'History from here; older output was not kept'. The card's acceptance allows this.
  - *Costs (c):* Tiny.
  - *Opens or blocks (c):* Honest, but it does not give you more history.
- **Rec: a.** Measure that the ring is the cause; then one ring in the daemon, with a size you set, and any cut said on screen.
  - *Why:* Fix the cause once, in one place, and never cut history silently (NO SILENT CAPS).
- **Needs you:** a (Rec) is a new Rust lane, one of the two Rust slots (DL-431). Say a, b or c; "ok" means a.
- **Missing to decide:** The ring size set on your Mac is unread, and the cause is unmeasured. Ruled since (DL-488, 2026-10-04): every replay carries the terminal's modes at its front, a cut alternate-screen replay gets a full repaint, and phone scrolling never takes control; the one ring in a must keep that. Size (a, b or c) is still yours.
- **Your answer so far:** b now, as the interim, by DL-524 (2026-10-05, board card d92650c7): the phone's replay is 2 MiB, existing installs too, and every ring between the terminal and the phone holds at least that much.
- **Ruled since — full phone history (DL-534 item 3)**, your "1. A" on card 60578539: build it in the sessions daemon with `alacritty_terminal`. The new dependency is approved (DL-382), to be pinned exactly. **Not built.**
  - Your follow-up: "doesn't that contradict 1? We won't be doing the work twice will we?" Answered by DL-535 item 9: the 100 ms redraw stopgap stays until full history lands, then is deleted in that lane. Nothing is done twice.
  - Also ruled: the history cover becomes a bar while you read (DL-526); the "older output" note shows only when it is true (DL-529).
- **Ruled DL-573 items 1 and 2** (card 866bcd2b): the phone's cover bar never hides history rows; room is added so the oldest rows show (item 1).
- **Card:** `39fd1b20`.
- **Unblocks:** Wave 1, Rust lane B: full phone history in the sessions daemon with `alacritty_terminal`.
- **Shapes:** [T12](#t12)

<a id="t3"></a>
### T3 · Wrapping on the phone

- **In short:** What is asked: fix bad wrapping on the phone: measure with real Claude Code first, and keep your rule that size moves only when the phone types (a, Rec)? Needs you: b needs a new ruling.
  - Needs you because b (the phone takes the size when it opens a terminal) goes against your DL-361 and needs a new ruling from you. a and c keep DL-361; "ok" means a.
  - Text and tables wrap badly on the phone.
  - One terminal has one size (DL-361). Whoever last typed in it owns the size.
  - When you only look on the phone, you see the Mac's width, scaled down.
  - Claude Code draws a table at the width it has when it prints, and it never redraws old lines. So a table printed at Mac width stays at Mac width.
  - When you type on the phone, the size moves to the phone, but only NEW output fits it.
  - Left alone: phone reading stays poor.
- **Words used:**
  - *owner (of a terminal)*: The device whose screen size the terminal uses right now.
  - *reflow*: A program redrawing its text for a new width.
  - *DL-361*: Your rule: 'ownership moves only on interaction inside that terminal, never on focus elsewhere'.
- **Ruled:** one PTY, one size; ownership moves on interaction (DL-361).
- **Options:** **a** measure first; keep 'size moves when the phone types'; write down how to read best · **b** the phone takes the size as soon as it opens a terminal · **c** document Claude Code's full-screen mode as the way to read on the phone.
  - *Means (a, Rec):* Run real Claude Code at three moments: Mac only, phone just looking, phone typing. Then fix by the cause found.
  - *Costs (a):* A measuring session in the real test tier (DL-457).
  - *Opens or blocks (a):* Keeps DL-361. Fixes only what the measurement shows.
  - *Means (b):* Opening on the phone resizes it, with no typing needed.
  - *Costs (b):* Breaks DL-361 item 1 and needs a new DL from you. The Mac's view of that terminal reflows whenever the phone opens it.
  - *Opens or blocks (b):* Better first look on the phone. Worse for the Mac if both are open.
  - *Means (c):* If Claude Code redraws its whole conversation after a resize, old tables would fit too.
  - *Costs (c):* Docs only.
  - *Opens or blocks (c):* Not proven that Claude Code does this.
- **Rec: a.** Measure with real Claude Code at three moments; then the phone takes the size when it types, plus documentation. Taking the size on open (b) breaks DL-361: only if you rule it.
  - *Why:* Find the real cause before changing a rule you made.
- **Needs you:** keep DL-361 (a, Rec, or c), or rule a new one (b)? Only you can change DL-361.
- **Missing to decide:** Nothing is measured. Whether Claude Code redraws its whole conversation after a resize is not proven.
- **Card:** `6bdf1f62`.
- **Unblocks:** Wave 6: reading real Claude Code on the phone (how its lines wrap there).
- **Shapes:** [S2](#s2)

<a id="t4"></a>
### T4 · Terminal name vs agent name

- **In short:** What is asked: for a terminal running an agent, does the list show the folder-and-command name, the agent's name, or both?
  - A terminal running an agent could show two names:
  - the terminal name (DL-462): folder plus running command, numbered only when two match. For example 'main · claude'.
  - the agent's name (DL-438): for example 'orch-main-1', the name you use to @ it.
  - DL-438 item 3: an agent IS one terminal session. So it is one thing with two names.
  - The question: what does the terminal list show for an agent's terminal?
  - Left alone: two lanes may build two different labels.
- **Words used:**
  - *DL-462 name*: Folder and command, with the project added once projects exist.
  - *agent name*: Settable, unique at any moment, and used for @ messages.
  - *custom name*: A name you type yourself. DL-462 says it shows on both the Mac and the phone.
- **Ruled:** a terminal's name is its folder and running command, with a counter only when two match (DL-462 item 1); once projects exist, project, folder, command and counter (DL-462 item 3); custom names on both devices (DL-462 item 2). An agent is named like `orch-main-1` (DL-438 item 4); an agent IS one terminal session (DL-438 item 3).
- **Ruled since:** DL-596 item 1 (a terminal name has a declared maximum, default 120 characters); DL-597 item 2 (author and agent names use a-z 0-9 - _ . only).
- **Options:**
  - **a** One name: an agent's terminal shows only the agent's name.
    - *Means:* An agent's terminal shows 'orch-main-1'. A plain shell shows folder plus command.
    - *Costs:* A new DL changing DL-462 item 1 for agent terminals.
    - *Opens or blocks:* One thing, one name, and it matches what you @. The folder and command are not shown in the list for agents.
  - **b** Two names shown: the terminal name, with the agent's name beside it.
    - *Means:* For example 'main · claude — orch-main-1'.
    - *Costs:* Longer rows, which matters on the narrow phone.
    - *Opens or blocks:* Keeps DL-462 as ruled.
  - **c** The agent's name on the board only.
    - *Means:* The terminal list shows only DL-462 names.
    - *Costs:* None.
    - *Opens or blocks:* You cannot tell from the list which terminal is which agent to @.
- **Rec: b.** Two names: the terminal's own name (its folder and running command, DL-462), with the agent's name beside it, e.g. 'main · claude — orch-main-1'.
  - *Why:* Two names: it keeps your DL-462 ruling and still shows the agent's name. Note: the earlier research (whole-terminal D4) recommended 'one name' ('one thing, one name'). The plan switched to protect DL-462 and gives no other reason. Where a name lives: a plain terminal's custom name stays with the session, which is fine because the terminal is gone when the session ends. An agent's name lives in the agents table.
  - plain shell: project, folder, command; a counter only when two match (DL-462 items 1 and 3);
  - agent terminal: the DL-462 name, with the agent's name shown beside it;
  - a plain terminal's custom name lives with the session; an agent's in the agents table.
- **Needs you:** should an agent terminal show the agent's name *instead* (a)? That needs a new DL superseding DL-462 item 1 for agent terminals. b and c keep DL-462 as ruled.
- **Missing to decide:** No mock-up of how wide a two-name row is on the phone.
- **Card:** `228f8c33` (closed; DL-462's source; not in the open-cards file).
- **Unblocks:** Wave 2, front end: one terminals list and its names (DL-462).
- **Depends on:** [T5](#t5) — the project part of a terminal's name (DL-462 item 3) is the project T5 decides.
- **Shapes:** [S7](#s7)

<a id="t5"></a>
### T5 · A terminal's project

- **In short:** What is asked: which project does a terminal belong to: the project active when it opened, the folder it opened in, or its current folder?
  - It decides which project's terminal list shows it (DL-429 item 2), and the project part of its name (DL-462 item 3).
  - Example: project 'hylla' is active, and bage is a project of its own. You open a terminal in bage's folder. Is it hylla's or bage's?
  - Second example: you open it in hylla's folder, then cd to bage's folder. Does it move?
  - Both 'folder it opened in' and 'active project when it opened' are stored once: a cd never moves the terminal. Only 'current folder' does.
  - a: the folder it opened in; if that folder is in no project, the project active then (Rec) · b: the project active when it opened · c: its current folder, following every cd.
  - **Needs you:** pick a, b or c.
  - This waits until projects exist (P1).
- **Words used:**
  - *active project*: the project the app shows on that device right now.
  - *project root*: the folder a project is declared at.
  - *cd*: changing folder inside the terminal.
- **Options:**
  - **a** The folder it opened in; the active project only when that folder is in no project.
    - *Means:* Matched to a project root once, at open, and stored. Opened in bage's folder: it is bage's, even if hylla is active. Opened in a folder no project holds: it takes the project active then. A later cd does not move it.
    - *Costs:* Match the folder to project roots once, at open.
    - *Opens or blocks:* Follows where you really were, and always has a project when one is active.
  - **b** The project active when it opened.
    - *Means:* Stored once. hylla is active, so it is hylla's, even if opened in bage's folder. A later cd does not move it.
    - *Costs:* Store the project on the terminal when it opens.
    - *Opens or blocks:* Always has a project. Can label a terminal with a project whose folder it is not in.
  - **c** Its current folder, re-checked on every cd.
    - *Means:* After cd to bage, it moves to bage's list.
    - *Costs:* Watch every folder change.
    - *Opens or blocks:* Terminals vanish from the list you are looking at.
- **Rec: a.** The folder it opened in decides; the active project is the fallback; changing folder (`cd`) does not move it. **Needs you**; it waits until projects exist.
  - *Why:* A terminal should not vanish from your list because you changed folder in it, so not c. The research wrote 'the active project, with the opening folder as the default' without saying which wins when they differ; this file reads it as a, folder first [inferred]. Pick b if the active project should always win.
- **Missing to decide:** what happens when no project matches and none is active. Depends on P1.
- **Card:** none.
- **Unblocks:** Wave 2, front end: which project each terminal belongs to.
- **Depends on:** [S1](#s1) — the active project is kept per device (S1), and a terminal opened from the phone runs on the Mac (DL-429); say whose active project is the fallback.
- **Depends on:** [P3](#p3) — nested sub-projects (P3 c) make one folder match two project roots; say which root a terminal takes.
- **Depends on:** [T1](#t1) — T1 a adds each terminal's folder, command and name to the daemon list; T5 picks the project from those facts.
- **Depends on:** DL-438 item 2 — a terminal needs a branch as well as a project; say which, and how a lane worktree (lanes/wt-ka) matches its project.
- **Shapes:** [K9](#k9), [I7](#i7), [P12](#p12), [T4](#t4)

<a id="t6"></a>
### T6 · The phone Paste key

- **In short:** What is asked: how should phone Paste work, and is adding the clipboard plugin (already pinned for the desktop) to the phone app a 'new dependency' that needs your approval under DL-382?
  - The Paste key on the phone does nothing.
  - On main, if reading the clipboard fails, the code now shows an alert (terminalClipboard.ts, since the paste fix landed).
  - On main, the clipboard plugin (tauri-plugin-clipboard-manager =2.3.2) is in the desktop app's Cargo.toml for Linux only. The phone app (mobile/src-tauri) does not have it.
  - The paste fix is built. It put the plugin in every desktop build (app/src-tauri/Cargo.toml, no platform condition), but still not the phone.
  - Question 1: how does phone Paste work? 1a (Rec) land the paste fix, read the iOS error, then add the plugin to the phone · 1b Paste opens Compose · 1c remove the key.
  - Question 2: does adding the plugin to the phone need your approval under DL-382? **Needs you.** 2a (Rec) yes, treat it as new · 2b no, it is an existing dependency. Worth a dated ruling either way.
- **Words used:**
  - *plugin*: a ready-made native piece the app uses, here for the clipboard.
  - *manifest*: the file listing a build's dependencies (Cargo.toml).
  - *Compose*: the phone text box where the normal keyboard, paste and dictation work (DL-453).
  - *lane / merge*: a separate working copy where a fix is built / bringing it into main.
- **Code:**
  - On main since the paste fix, a failed read in `readTerminalClipboard` returns null and the failure shows (`ClipboardAlert`) ([terminalClipboard.ts](app/src/modules/terminal/lib/terminalClipboard.ts)). The phone stays on the web clipboard, because the phone shell does not register the clipboard plugin.
  - The plugin is in app/src-tauri/Cargo.toml (`=2.3.2`), absent from mobile/src-tauri.
- **Options:**
  - **1a** Merge the paste fix, then add the plugin to the phone.
    - *Means:* Question 1. Land the paste fix, read the error iOS shows, then add the clipboard plugin to the phone. One-tap Paste works on the phone.
    - *Costs:* A small Rust change; one more native plugin in the phone app. Maybe a DL-382 approval (question 2).
    - *Opens or blocks:* Same plugin and version as the desktop.
  - **1b** The Paste key opens Compose.
    - *Means:* Question 1. You paste with the phone's own paste inside Compose.
    - *Costs:* No new plugin.
    - *Opens or blocks:* One extra tap.
  - **1c** Remove the Paste key.
    - *Means:* Question 1. Paste only inside Compose.
    - *Costs:* The least code.
    - *Opens or blocks:* No one-tap paste.
  - **2a** Yes: adding the plugin to the phone needs your approval.
    - *Means:* Question 2. A short written case first (why, licence, advisories, upkeep), then your yes. DL-382 item 1 also covers 'a new direct use' of a crate, and a change that brings new crates into a build.
    - *Costs:* One short write-up and one yes from you before 1a's last step.
    - *Opens or blocks:* Sets the rule: a crate already in one Hylla build still needs your yes to enter another. The same then applies to the paste fix taking it from Linux to Mac and Windows.
  - **2b** No: it is an existing dependency, added without asking.
    - *Means:* Question 2. Added at the desktop's pinned version, with no write-up.
    - *Costs:* The phone build gains the plugin's phone-side code with no written check of it.
    - *Opens or blocks:* Sets the rule: a crate in one Hylla build may enter another without approval. Worth a dated ruling either way.
- **Rec: 1a + 2a.** Land the paste fix, read the iOS error from its alert, then add the clipboard plugin the desktop already pins to the phone app; and treat that as a new dependency that needs your yes.
  - *Why:* 1a uses a plugin we already pin and trust, after proving the phone really needs it. 2a: the phone build would take in native code it has never used, which is what DL-382 item 1 asks you to approve. The write-up is short, because the crate is already vetted for the desktop.
- **Needs you:** question 2, does an existing dependency in a new build need DL-382 approval?
- **Missing to decide:** the exact iOS error is not read yet. You chose to land the paste fix (board card 442db998, D), the first step of 1a; it is built. It took the plugin from Linux to every desktop build without a DL-382 write-up, so say whether that landing also answers Question 2, or answer Question 2 here.
- **Your answer so far:** 1a + 2a, by DL-522 (2026-10-04, board cards 7824d994 "Your recs!" and 0d36e184): `tauri-plugin-clipboard-manager =2.3.2` is approved for the phone app under DL-382; no test touches this Mac's real clipboard. A native one-tap edit menu is asked before release, not here.
- **Ruled, not proven on device.** Card 89ee857a (Ready): "Long-press paste landed. The Paste key itself isn't proven fixed; it goes into the phone keys round."
- **Card:** `89ee857a`.
- **Unblocks:** Wave 6: the phone's Paste key.
- **Shapes:** none

<a id="t7"></a>
### T7 · Terminals in the graph

- **In short:** What is asked: two questions. 1: who owns the record of a workflow run, the audit log alone or both it and the board (cards 1a, 1b)? 2: is a terminal a dot in the graph (cards 2a, 2b)? Rec: 1a + 2a.
  - Question 1: today one workflow run is recorded twice.
  - The board makes a run node for each workflow run and links each step's card to it (work.run and step_of, work_projection.rs).
  - The audit log has its own runs table. The two are matched only by id text, with no link.
  - SPEC INV-213: the board may point at an audit record by id, but never holds the audit rows.
  - Question 2: is each terminal its own dot in the graph, or is the agent in it a person-or-agent entry (I1)?
  - Left alone: two records of one run can disagree.
  - No answer needed unless you want 1b or 2b: "ok" accepts 1a + 2a. 1a works only if U1 is b, which needs you there.
- **Words used:**
  - *work.run / step_of*: the board's run node, and the line from a card to it.
  - *identity*: an entry for a person or agent, with a UUID and a name (I1). It is a row, not a dot on the board.
  - *anchor*: a small node holding the address of something in another database (F1).
- **Q:** Who owns the record of a workflow run, and is a terminal a dot in the graph?
- **Code:** the board already has a run: `WorkNodeKind::Run` (`work.run`) with `WorkEdgeKind::StepOf` (card → run) ([lib.rs](crates/hylla-work/src/lib.rs)). U1 adds audit run nodes. Two run records, no rule between them.
- **Options:**
  - **1a** The audit log owns the one run record; a card links to it.
    - *Means:* The board keeps no run of its own. A card has one line to an anchor that points at the audit run. The board's run node is retired, or becomes that anchor.
    - *Costs:* The board view's run list (work_board.rs), the projection (work_projection.rs) and their tests (hylla-work, hylla-fe-api, and CLI tests such as serve_workflow_run.rs and workflow_run_projects.rs) must read through the anchor.
    - *Opens or blocks:* One fact in one place (DL-203). Needs U1 = b.
  - **1b** Keep both run records, the board's and the audit log's.
    - *Means:* No change.
    - *Costs:* None now.
    - *Opens or blocks:* The two can disagree.
  - **2a** A terminal is not a dot in the graph; the agent in it is a person-or-agent entry (an identity).
    - *Means:* No dot per terminal. The agent working in it has one entry, with a UUID and a name (I1), and its runs point at that entry.
    - *Costs:* Nothing new here; the entry comes from I1 and I2.
    - *Opens or blocks:* Fewer dots on the board. You do not see agents as dots beside cards.
  - **2b** Each session is an agent dot on the board.
    - *Means:* You see agents as dots beside cards, linked to the cards and files they touched (research D9-a, which suggested it for later).
    - *Costs:* Needs agent UUIDs first (I2). Does not by itself remove the double run record.
    - *Opens or blocks:* More dots on the board.
- **Rec: 1a + 2a.** The audit log owns the one run record, and a card links to it. A terminal is not a dot in the graph; the agent in it is an identity (a person-or-agent entry).
  - *Why:* 1a: one run record, owned by the log, so the same fact is not stored twice. 2a: an agent is already one entry (I1), so it needs no second record as a dot. 2b was suggested only for later (research D9-a).
  - a terminal session is not a node; the agent is an identity ([I1](#i1));
  - audit owns the run ([U1](#u1)); a card links to its audit run by one line to a small pointer node (an anchor, F1);
  - the board's own run dot and its card-to-run line (`work.run`, `step_of`) retire, or become that anchor. Not checked: who reads the board's run dot today.
- **Missing to decide:** readers found by search: work_board.rs, work_projection.rs, and tests in hylla-work, hylla-fe-api and hylla-cli. Not traced: whether the front end reads the board's run list elsewhere.
- **Card:** none.
- **Unblocks:** Wave 7: the one run record in the audit log, and how a terminal shows in the graph.
- **RULED (orch, DL-337 item 10):** retiring `work.run` and `step_of` (1a) is a second data step, in Wave 7. Wave 2's data step ([B4](#b4)) does not wait for T7, [U1](#u1) or [U6](#u6). DL-445 item 4 allows one data step per schema change.
- **Depends on:** [U6](#u6) — under U6 yes, one run record per agent covers interactive agents too.
- **Shapes:** [U5](#u5), [B13](#b13)

<a id="t8"></a>
### T8 · Which commands go silent

- **In short:** What is asked: build the 'command went silent' alert (already ruled, DL-448) by extending the existing long-command notice, plus a 'quiet is normal' mark for commands meant to be silent?
  - You answered board question Q13 with NOTIFY: Hylla only tells you a command went silent, and it stops only if you tap 'stop'. That is now DL-448.
  - A command can go quiet, for example stuck on a Mac permission pop-up with nobody at the Mac.
  - DL-448: after a time you set, Hylla tells you (on the phone too) and offers a stop button. It never stops the command itself.
  - Today: no code for this was found (keyword search only).
  - Closest today: the 'long command' notice. It fires when a long command FINISHES, not when one goes silent (notices.rs NoticeKind::LongCommand, with a per-device long_command_ms). There is also an 'Attention' notice for a terminal that needs your attention.
  - The question: build it by extending that notice, plus a 'quiet is normal' mark? (Your note card `83728aae`, 'N: which commands go silent', lists such commands.)
- **Words used:**
  - *NOTIFY*: your answer to board question Q13. Hylla only tells you; the command stops only if you tap 'stop'. The other choice was AUTO: Hylla stops it by itself.
  - *note card ('N:')*: a board card whose title starts 'N:' is a note to you; 'Q:' is a question.
  - *notice*: An alert to the Mac and the phone.
  - *long_command_ms*: Your per-device time that counts a command as 'long'.
  - *'quiet is normal' mark*: A tag you or an agent set on a command that is meant to stay silent, like a dev server.
- **Ruled:** Hylla tells the person and "does not stop the command by itself" (DL-448 items 1-2); the time is declared (item 3).
- **Code:** no DL-448 implementation found (keyword search). Nearest: `NoticeKind::LongCommand` with a declared per-device `long_command_ms`, already pushed to the phone ([notices.rs](crates/hylla-settings/src/notices.rs); app/src-tauri `notices/mod.rs`). It fires when a long command FINISHES, not when one goes silent.
- **Options:**
  - **a** Extend the long-command notice, and add a 'quiet is normal' mark.
    - *Means:* One notice system gains a 'silent for N seconds' alert. A dev server marked as quiet never alerts.
    - *Costs:* Moderate. The mark is a new declared setting.
    - *Opens or blocks:* Reuses the path that already reaches the phone.
  - **b** Extend the notice, with no mark.
    - *Means:* Every silent command alerts after the time.
    - *Costs:* Less.
    - *Opens or blocks:* A dev server or 'tail -f' alerts you every time.
  - **c** A separate new notice.
    - *Means:* A second system beside the long-command one.
    - *Costs:* Duplicate code. Q1 (look for existing code before writing new) argues against it.
    - *Opens or blocks:* Two places to keep in step.
- **Rec: a.** Keep your NOTIFY answer (Hylla tells you; it never stops the command itself). Build it by extending the long-command notice, not a second copy ([Q1](#q1)). Add one 'quiet is normal' mark, kept as a setting you can edit, that you or an agent can set on a command known to run quiet, so it never alerts.
  - *Why:* It reuses the notice that already reaches the phone. The mark stops alarms for commands meant to be silent. Note: the behaviour itself is ruled (DL-448); only the mark is new.
- **Missing to decide:** 'No implementation found' is one agent's keyword search, not proven.
- **Card:** `83728aae`.
- **Unblocks:** Wave 4: the 'command went silent' notice, with a 'quiet is normal' mark.
- **Shapes:** [S3](#s3)

<a id="t9"></a>
### T9 · Protected folders for agents (board Q12)

- **In short:** What is asked: refuse agents, by default, from the Mac's protected folders (Downloads, Documents, Desktop and so on), using the list the file explorer already has?
  - Should agents be refused, by default, from the Mac's protected folders: Pictures, Music, Movies, Desktop, Documents, Downloads, Library, iCloud Drive and cloud storage?
  - Touching one pops a Mac privacy prompt ('… would like to access …'). With nobody at the Mac, the agent freezes.
  - The app's file explorer already has this exact list, as a setting (explorer.protected_paths in protected.rs, seeded with those 9 folders).
  - Today the agent rules do not name these folders: the names appear only in that explorer file (keyword search).
  - This fits DL-450: working agents stay limited, and wider access goes only to a separate system agent, with your yes. (Board Q12.)
- **Words used:**
  - *protected folder*: A folder macOS guards behind a privacy prompt.
  - *deny default*: A shipped rule that refuses an agent access. You can remove it.
  - *declared*: Stored as a setting you can edit, not compiled in.
- **Code:** the app's explorer already treats protected folders as a declared set: `ProtectedSet`, key `explorer.protected_paths` ([protected.rs](app/src-tauri/src/modules/fs/protected.rs)). Whether the agent deny default names them: not proven.
- **Options:** **a** yes: by default, agents are refused the Mac's protected folders, using the list the app's file explorer already has · **b** no rule.
  - *Means (a, Rec):* The agent is refused at once and moves on, instead of freezing.
  - *Costs (a):* Wire the agent defaults to read the explorer's list. If an agent truly needs Downloads, you allow it.
  - *Opens or blocks (a):* One list, not two. Fewer frozen agents.
  - *Means (b):* Rely on setup prompts and on the silent-command notice (T8).
  - *Costs (b):* None now.
  - *Opens or blocks (b):* An agent can still freeze. You only hear about it after the T8 wait time.
- **Rec: a.** Yes: by default, agents are refused the Mac's protected folders (a deny default), using the same editable folder list the app's file explorer already uses. One list, not two ([Q1](#q1)).
  - *Why:* It stops the freeze in the common case and uses a list that already exists. It is a default, not enforcement.
- **Missing to decide:** not proven that the agent rules leave these folders out: only a keyword search was run.
- **Card:** `fdd15d8d`.
- **Answered (DL-535 item 3)**, card 373fff9b item 8: an editable default rule keeps agents out of Downloads, Documents and Desktop.
  - Note: the ruling names three folders; this box's Rec reused the explorer's nine.
- **System agent answered (DL-535 item 6)**, card 373fff9b item 13: fresh for each request; your approvals last and are listed with a Remove button; plain code performs the action, not the model.
- **Product facts since (done card 45f2d697):**
  - App file walks never follow links or open protected folders (built).
- **Unblocks:** Wave 5: agents refused Downloads, Documents and Desktop by default.
- **Shapes:** none

<a id="t10"></a>
### T10 · Smaller terminal items

- **Updated 2026-10-06 — read this first:**
  - **The image question below is overtaken** (card 32d38bf8):
    - Built under DL-542: a native drop catch keeps a dropped or promised file. Photos and Safari drops: card aa0e64c8.
  - **Fix 1 is replaced** by your rule on card 28bf1880: the keys panel never covers the terminal, groups open one at a time, and it folds away and comes back (card 4304e8fb).
  - **Open, card 28bf1880 item 1:** Mac key labels: esc, tab, ctrl, ⌥, ⌘, ⇧, arrows, home/end, pg up/pg dn, del. See DL-521 item 6 (symbols where the keyboard uses one).
  - **Fix 3** follows DL-547: proven by counted work; time is shown, never gated.
  - **Terminal font** (cards 7e1f11ab, e7164c53):
    - The WebGL terminal renderer draws letters on a hidden canvas, where macOS will not use fonts you installed; the fix loads the installed font file itself.
    - You declined the workaround (WebGL off): "I want it done right (make sure it worked!)".
    - Built: the terminal follows the General size, with real font detection and correct letter width.
- **In short (as first written):** What is asked: one fact from you: when you pressed Cmd+V and the image arrived as the PNG icon, had you copied it as a FILE in Finder or as picture data (a screenshot)? Plus three small fixes shown for information.
  - Four small terminal items. Only one asks you something.
  - Your question (card 8dcc6e16): on 2026-10-02 you sent six images into Claude Code through Hylla's terminal. All six arrived as the same picture: the Mac's plain 'PNG' file icon. One (image 7) was dragged in; one (image 8) was pasted with Cmd+V. How the other four came in is not recorded. You said: 'cmd v did work before for images.'
    - When you pressed Cmd+V, had you copied the image as a FILE in Finder, or as a picture (for example a screenshot to the clipboard)?
    - Why it matters: copying a file in Finder puts the file's ICON on the clipboard, in any terminal. If so, the Cmd+V case is the Mac, not us. The drag case looks like ours: a normal terminal types the file's path, and Claude Code then loads the real picture. Not yet measured.
    - Answers: a 'copied as a file in Finder' · b 'copied as a picture or screenshot' · c 'I don't remember' (then we test both).
  - For information, the Rec ('fix'):
    1. The phone's Keys panel (Control, Option, F-keys) opens as a pop-up today. Draw it in place on the bar, like Compose. Fewer patches.
    2. Two pieces of code both track the phone keyboard; one redraws on every screen change. Keep one.
    3. The desktop terminal feels slow (card d89452a5). Measure the time from key press to screen, against upstream terax, before any speed work.
- **Words used:**
  - *Keys panel / Keys sheet*: the phone's panel of extra keys.
  - *terax*: the open-source terminal app Hylla's desktop is forked from.
- **Options:**
  - **a** I had copied it as a file in Finder.
    - *Means:* The Cmd+V icon is the Mac's doing: Finder puts the file's icon on the clipboard, in any terminal. Only the drag case is looked into.
    - *Costs:* Nothing to fix for Cmd+V.
    - *Opens or blocks:* The drag fix goes ahead alone.
  - **b** I had copied it as a picture or a screenshot.
    - *Means:* The Cmd+V case is ours too: picture data should arrive as the picture.
    - *Costs:* Cmd+V is looked into as well as the drag.
    - *Opens or blocks:* Two fixes, not one.
  - **c** I don't remember.
    - *Means:* Both ways are tested.
    - *Costs:* One more test.
    - *Opens or blocks:* The answer comes from the test, not from memory.
  - **fix** The three small fixes, for information.
    - *Means:* The Keys sheet draws in place; one keyboard tracker; measure speed before any speed work.
    - *Costs:* Small front-end work, plus one measurement.
    - *Opens or blocks:* Removes duplicate code and finds causes before fixes.
- **Rec: fix.** Do the three small fixes: the Keys sheet draws in place; one keyboard tracker; measure key press to screen against upstream terax before any speed work. No Rec on the image question (a, b or c): only you know how you copied it before Cmd+V.
  - *Why:* Each fix is the smallest step that removes duplicate code or finds the real cause first.
- **Needs you:** one fact only you know: before you pressed Cmd+V, how had you copied the image? a, b or c. The three small fixes go ahead unless you object.
- **Missing to decide:** your answer on how the image was copied.
- **Card:** `8dcc6e16`, `d89452a5`.
- **Unblocks:** Wave 6: the smaller terminal fixes (Keys panel in place, one keyboard tracker, measure speed first), and how a pasted image is handled.
- **Shapes:** none

<a id="t11"></a>
### T11 · Every process Hylla starts is controllable, and ending one asks you (stopping harmful actions is valv's sandbox)

- **In short:** today an agent either gets blanket "kill" rights or you run it yourself. Hylla should never force that choice. Raised 2026-10-09 (card 871d67fd) after Claude Code refused a checked kill of a stale service.
- **Your idea:**
  1. **Everything Hylla starts is listed and controllable in the app:** terminals, background services, agent runs, anything. Closing a terminal tab asks: keep it running in the background, or end it now.
  2. **Agents stop processes through an MCP tool.** By default every call asks you to Allow or Deny. On Deny you can tell the agent why, or add context.
  3. **Levels, like Claude Code's guardrails:**
     - stopping something the agent itself started (a Python script) needs no prompt;
     - `kill`, workarounds, and ending what Hylla didn't start or what's above the agent's level always ask.
  4. **An "allowed" list** of process kinds agents may start and stop without a prompt. You set it in the app, and maybe per folder or repo in `.hylla` settings.
  5. **Nothing ends without your yes** unless the allowed list or the agent's level covers it. Every Allow or Deny is audited.
- **Ties in:** lagom authority gating (L5 agent levels); the board's question/answer approvals (DL-596's "an answer approves one change" is the same shape); T1's one terminal list; terminal list and close in Settings, MCP and the CLI.
- **Split by your words (DL-621 item 4):** valv's sandbox must "prevent agents from running certain commands beyond just preventing secrets going out". Blocking a command is valv's ([K8](#k8)). Since DL-624 item 4, valv is not a tool gate; its sandbox stops reading held secrets. It also stops actions that could harm your system (DL-624 item 4). This box keeps the list of what Hylla starts and the Allow/Deny prompts. Where one ends and the other starts is valv's process-control research (card 3e260a66).
  - Valv's round 3 proposes: a kernel rule (a process may signal only inside its own sandbox) plus a per-run profile. Valv stops only its own children; everything else is a Hylla button. A process registry, grants and an MCP stop tool come later. Proposed, not ruled.
- **Rec:** decide with valv's research in hand. Until then, ending processes stays with you, or with the app's own Close buttons.
- **Card:** `871d67fd`.
- **Unblocks:** one list of everything Hylla starts; an agent stop-process tool with Allow/Deny
- **Depends on:** [T1](#t1) — T1 lets agents kill any terminal over MCP (DL-429 item 5); T11 says ending a process asks you by default. Say which wins.
- **Depends on:** [L5](#l5) — 'ending what is above the agent's level always asks' depends on how levels are set (DL-534 item 7).
- **Shapes:** [U1](#u1)

<a id="t12"></a>
### T12 · What terminal history Hylla keeps, and whether it should (planning question; maybe after release)

- **In short:** your question (2026-10-09, card 56c49b5b): how is terminal history managed, and should it be? It touches more than terminals.
- **What exists:**
  - The terminal service keeps a ring buffer of recent output per session, so a reattach or a phone can redraw it. It's lost when the service ends.
  - DL-534 item 3 rules full phone history in the service, using `alacritty_terminal`. Not built yet (T2).
- **Questions for the prototype talk:**
  1. **What is kept:** screen output only, typed commands, or both? For how long, and how much per session?
  2. **Where:** memory only, or on disk? Survives a restart or update? Which database (work.db, audit.db, its own)?
  3. **Secrets:** output can show keys and tokens. Is history redacted, encrypted, or kept short on purpose?
  4. **Who reads it:** you on every device, agents (through MCP, under lagom), search, the graph (T7)?
  5. **Same question beyond terminals:** agent transcripts (audit.db retention is already settable), workflow runs, applet sessions (A6), board history. One retention rule for all, or one each?
  6. **Delete and export:** can you clear a session's history, or export it?
- **Rec:** decide 1–4 for terminals in the prototype talk. Item 5 may be post-release. If so, it goes to the pre-release card with a link here.
- **Ties in:** T2 scroll-back, T7 terminals in the graph, T11 process control, A6 applet sessions, P11 secrets.
- **Unblocks:** where terminal history lives and how long it is kept
- **Depends on:** [U5](#u5) — item 5 asks for one retention rule; U5 is the audit retention rule (and DL-480 item 3, through K7).
- **Depends on:** DL-466 item 1 — a new store must be a graph; [A3](#a3) rules how far that reaches.
- **Shapes:** none

---

<a id="sec-a"></a>
## A · Applets

- **In short:** What is asked: context: the applets section (A1-A6); what an applet is and which questions are in it.
  - This section is about applets. NOT a choice.
  - Applet = a small app you build yourself, like a crossword or a learning quiz. It runs inside Hylla on the phone or the Mac.
  - Ruled: an applet is its own project (DL-343 item 3). Applets are MVP 'in full', with examples and templates (DL-419 item 4). Hylla refuses an applet that breaks the phone's rules, loudly, before it reaches the phone (DL-437 items 1-2).
  - The playable comparison comes before the applet design session (DL-682). Read A0 for that bounded prototype, then A1 for source and runtime identity.
  - A2, A3, A4 and A6 keep their unresolved choices. A5 waits on P8. The prototype does not settle them or complete the ruled applet scope.
  - Needs you: A2 part 2 (what 'in full' includes) and A3 (is applet data a graph).
  - A6 is the list parked for the later applet design session.
- **Open — the second, play-only app** (no box yet; links A1-A6 and [S9](#s9)):
  - Your words: two app versions, "full capability and one that is lite that is meant to only run things that are already built". No editing. People build their own applets with the full app plus the desktop.
  - It runs applets the person built, on their own computer, with their own data.
  - "hylla-lite so to speak. NOT the name we would use": the name must share the Hylla root and work for both apps.
  - The TestFlight card proposed "Hylla Workbench" (full) and "Hylla Play" (lite). You accepted Workbench as a temporary App Store Connect label ("temp for now so we can move on! good recs btw!"); DL-549 item 1 records it as a changeable label.
  - Unruled: the play app's name and its exact scope. **Needs you**, in the applet design session.
- **Words used:**
  - *applet*: a small app you build that runs inside Hylla; you grant it what it may do (DL-343).
  - *project*: your 'where am I': a repo, folder or ingested artifact (DL-419 item 1).
  - *manifest*: the applet's own list of what it is and what it needs.
  - *sync*: keeping phone and Mac data the same.
  - *debaters*: three agents that argued every decision: Foundation (fewest fixed rules), Path (shortest road to daily use), Person (you, on Mac and phone).

<a id="a0"></a>
### A0 · Agent-made views and applets: playable comparison

- **Ruled (DL-682):** templates filled from JSON or MCP and custom applets are both first-class. Templates give a fast, consistent presentation path. Custom applets permit bespoke behaviour. Hylla's components are offered, never required.
- **View:** a trusted template plus schema-checked data. The payload contains no executable code; strings display as text. A view does not count as an MVP applet example.
- **Applet:** custom executable code, with declared rights and an enforced execution boundary. Its runtime stays separate from its source project; a link or runtime grant gives no source-edit authority (DL-665).
- **First comparison:** [A4](#a4), the offline crossword and reconnect question, in three forms from one fact table:
  1. Short text plus a figure.
  2. A custom explorer that lets the person construct and step through a clash.
  3. In-app procedural motion, with play, pause, step and captions.
- **Change test:** flip the scenario assumption that the Mac never writes phone-owned data. A checker separate from the generator identifies every stale part. Each dependent explanation must update or be flagged stale. This is a scenario comparison, not a selected sync policy.
- **Order and platforms:** the prototype precedes the applet design session; this changes DL-419's order, not its scope. Custom code runs on desktop first. The phone first gets template views and motion through Hylla's controls. Phone custom code follows enforced and tested phone rules and trust checks (DL-437, DL-420); phone applets remain MVP. The prototype does not decide [A2](#a2) Part 2's in-app page-host scope.
- **Host-owned safety:** generated content cannot draw Hylla's authoritative controls, mark its own checks passed or hide a failure. Failed checks leave the host's failure notice visible. Template data checks do not replace the executable applet boundary.
- **Editable checks:** a11y, contrast and similar default checks are editable by the person; agents may only tighten them (DL-665). A pass means “automated checks passed”, not “accessible”. Real desktop and phone use still decides, with the required automated checks actually run.
- **Motion and video:** in-app procedural motion comes first; no new dependencies is the target. Narrated or exported video needs a later developer decision. Any keys use Valv.
- **Lifetime:** ending a session, keeping a result, saving an applet and deleting are separate acts. Closing a view deletes neither source nor input. [A3](#a3)'s save-storage scope and [A4](#a4)'s allowed writers need agreement before durable state is built.
- **Still owed:** several real applet examples and templates, the learning-app example, phone applets and the required offline behaviour. This comparison is neither applet-host acceptance nor completion of that scope.

<a id="a1"></a>
### A1 · What an applet is

- **In short:** The running applet is separate from the code project that made it, with an explicit link between them (DL-665). Running it or attaching its card grants no source access. The source project's representation and the runtime's storage shape remain technical planning choices, not one automatically shared record.
  - Applet = a small app you build yourself, like a crossword, that runs inside Hylla on the phone or the Mac.
  - Already ruled: an applet is its own project (DL-343 item 3). Applets are in MVP 'in full' (DL-419 item 4).
  - Example: your crossword shows in the Projects list with an 'applet' tag, beside 'hylla' and 'bage'.
  - Why it matters: it decides whether an applet gets a project's folder trust, .hylla/ folder, branches and data limits for free, or needs its own copies of each.
  - If left alone: the applet wave has nowhere to put an applet. Nothing of an applet exists in code today.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *project*: Your 'where am I': a repo, folder or ingested artifact you work in (DL-419 item 1).
  - *kind: applet*: A tag on the project record saying 'this project is an applet'.
  - *.hylla/ folder*: A folder tracked in git inside a project that carries its declarations (workflows, agent definitions and the like) for that project only (DL-465).
  - *pinned data scope*: The fixed list of data an applet may read: which artifact, which branch, which version, set in advance (DL-340 item 4).
  - *switch the device's project*: Moving the whole app on that device (board, files, terminals) to another project. See S1.
- **Ruled:** "An applet is its own project" (DL-343 item 3). Applets are MVP "in full" (DL-419 item 4).
- **Ruled relationship (DL-665):** model the runtime separately from its originating code project and link them explicitly. The runtime can be outside project navigation; running it need not switch the device's selected project. An applet agent edits its source only under declared authority naming the project and branch. A project tagged 'applet' remains a possible source-project representation, never an automatic grant of its trust, data scope or edit permissions to the runtime.
  - *Means (a, source-project option only):* The source is a normal project tagged 'applet', listed in Projects with an 'applets' filter. Its separate runtime links back to it and receives no source access from that link. Opening the runtime need not switch the device's project. The tag is not a ruling on runtime storage.
  - *Costs (a):* Small, on top of the projects table (P1).
  - *Opens or blocks (a):* The source project can carry folder trust, declarations and branches. The linked runtime receives only its separately declared capabilities and pinned data scope; it does not inherit source-project access. Whether the runtime has its own board remains open.
  - *Means (b, a folder inside a host project):* Your crossword lives as apps/crossword/ inside, say, the hylla repo, and the hylla project lists it.
  - *Costs (b):* Medium: projects need a list of children, and each applet needs its own fixed list of data it may read (pinned data scope).
  - *Opens or blocks (b):* Fits a repo that holds several applets. Applet work sits on the host project's board. Reads DL-343 'its own project' loosely.
  - *Means (c, a separate applet list and screen):* An 'Applets' screen with its own records; each applet points at a folder, maybe at a project.
  - *Costs (c):* Medium: a new store, a new screen, and a fixed list of data each applet may read (pinned data scope).
  - *Opens or blocks (c):* Two lists to keep in step with projects. No board link unless added. Needs its own sharing story (A5, S9).
  - *Why:* A source project may reuse normal project machinery without conflating development authority with runtime capabilities. DL-665 requires the explicit runtime/source distinction regardless of the eventual storage representation.
- **Missing to decide:** Rests on P1 (where projects are stored), not yet answered. Whether each applet gets its own board is not asked anywhere.
- **Card:** `d6d0037d`.
- **Unblocks:** Wave 6: applets, starting with the real-device test, then storage, address and frame.
- **Depends on:** [B1](#b1) — an applet is a project (DL-343), so B1 a gives each applet its own board file; this box says that was never asked.
- **Depends on:** [P2](#p2) — P2 makes a project's kind a label you declare; the applet machinery keys off the 'applet' tag.
- **Depends on:** [P3](#p3) — under P3 c an applet folder in a host repo (apps/crossword) becomes a sub-project, and by default (L4, answered 2026-10-30) the host's orchestrator reaches its cards, unless a declaration changes that reach.
- **Depends on:** [S4](#s4) — S4 switches the device to a tapped item's project, and running an applet does not; an applet notice tapped in the bell meets both rules.
- **Shapes:** [A2](#a2), [A3](#a3), [A4](#a4), [A6](#a6), [P8](#p8), [A7](#a7), [K9](#k9)

<a id="a2"></a>
### A2 · What an applet reads; what "in full" means

- **In short:** What is asked: Part 1: what Hylla data may an applet read (own only / plus pinned reads / plus its board)? Broad local retention is required; raw corpus replication and retained query-result scope are unresolved. Part 2: what does 'applets in full' include for MVP beyond examples and templates?
  - Two separate questions. Part 1 has a Rec (1b). **Part 2 needs you** (a scope call, DL-348 item 11); it has no Rec.
  - Part 1: 1a own data only · 1b (Rec) plus pinned read-only queries while the app is open and linked · 1d plus its own board through that link. Former 1c does not authorize raw corpus replication; the retained-data requirement needs its exact corpus/query-result scope settled. Part 2: 2a examples and templates only · 2b also some owed pieces (you name which).
  - Example: a quiz on bage's code must read bage's graph. A crossword needs only its own saved grid.
  - Ruled: an applet reads Hylla data only through a pinned query, never the raw database (DL-340 item 4).
  - Ruled: the first applet we build is a learning app over an ingested corpus (DL-340 item 6).
  - Ruled: 'in full' = 'several examples, several templates' (DL-419 item 4). Whether it means more was asked once (card 4d8d690a), withdrawn and never answered.
  - Required: offline applets keep their packaged runtime assets and own data. Broader project-data retention is the default (card 7e976624), with user controls; this does not choose a raw corpus-database replica. Offline applet packaging and applet-data changes remain required.
  - Part 2, each additional owed piece, yes or no for MVP:
    - Applets' own settings (DL-362 item 3; card says 'mvp: unclear'): each applet has its own typed settings, separate from Hylla's. Small to medium (research AP-6). A5 part 1 then decides where they live.
    - Full and lite editions (DL-340 item 3): two phone app builds from one codebase; lite runs applets but cannot build or edit them. Not sized.
    - In-app page host (card says 'mvp: later'): not written anywhere for applets. Its card points at DL-348 item 13, which is the phone app running Hylla's own screens. Cost unknown.
    - None of these additional pieces: MVP ships several example applets and templates; ruled user-marked offline applets remain included.
  - If left alone: the bridge between applet and Hylla cannot be designed, and nobody knows which owed pieces are MVP.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *corpus*: everything Hylla has ingested, as one searchable graph.
  - *pinned query*: a read where artifact, branch and version are fixed in advance, so it cannot wander to other data.
  - *bridge*: The one message channel between the applet's sealed box and Hylla. Only declared, approved calls pass (card d6d0037d).
  - *linked*: The phone is connected to your Mac over the phone link. The Mac answers the phone's requests.
  - *offline applet*: An applet you mark for offline use, keeping packaged runtime assets and its own data. This mechanism does not settle the wider retained corpus/query-result or source scope.
  - *full and lite editions*: Two builds of the phone app from one codebase; lite runs applets but cannot author or edit them (DL-340 item 3).
- **Ruled:** "several examples, several templates" (DL-419 item 4); a "SCOPED, PINNED query surface" (DL-340 item 4).
- **Options:** **1a** own data only · **1b** own data plus pinned read-only queries, answered by the Mac while the app is open and linked · **1d** 1b plus read-only access to its own project's board over that link · **2a** 'in full' = examples and templates only · **2b** 'in full' also covers some owed pieces. Offline applets and broad retention are required; a raw corpus replica is not selected, and exact retained-query scope remains open.
  - *Means (1b, Rec):* The crossword reads its own saves. The learning app reads bage's graph through pinned host queries. Retained results may need offline use under the project retention setting; scope and invalidation are unresolved, not limited here to applet-owned saves.
  - *Costs (1b):* Small extra on top of the bridge: one pinned read call sent over the existing link.
  - *Opens or blocks (1b):* Opens the learning-app example (DL-340 item 6) through pinned host reads. Offline use of retained results needs scope and invalidation rules. Every pinned read can be logged in audit.
  - *Means (1a):* An applet sees only what it saved itself. No corpus at all.
  - *Costs (1a):* Smallest bridge.
  - *Opens or blocks (1a):* Blocks the learning-app example that DL-340 item 6 names as the first applet.
  - *Former 1c, scope unresolved:* a raw phone corpus replica is not selected. Pinned host queries remain the proposed read surface; which results remain usable offline under project retention needs design without bypassing scope, version or access controls.
  - *Means (1d):* A planner or dashboard applet could show the crossword project's cards.
  - *Costs (1d):* Cheap once boards are graphs with a scope.
  - *Opens or blocks (1d):* Widens what an applet can see; ties applets to the board design (B section).
  - *Means (2a):* MVP ships several example applets and several templates, with no additional pieces beyond the ruled user-marked offline applets.
  - *Costs (2a):* Smallest MVP.
  - *Opens or blocks (2a):* Leaves the in-app page host and applets' own settings outside this proposed scope; it cannot defer required offline applets or broad retention, and does not choose a raw corpus replica.
  - *Means (2b):* You name which additional pieces: applets' own settings, full and lite editions, in-app page host (each explained in the In short). Offline applets remain required either way.
  - *Costs (2b):* Each adds MVP work; the page host is not even defined for applets.
  - *Opens or blocks (2b):* Sets the remaining applet scope; exact corpus/source retention and offline development edits need separate scope decisions.
- **Rec: 1b.** An applet reads its own data, plus read-only pinned queries over its project's artifacts and resources, answered by the linked host, with retained results subject to scope, version and access rules still to design. Part 2: **No Rec**, it is a scope call only you make. **Needs you:** 2a or 2b.
  - *Why:* 1b lets the first example (a learning app over your corpus) work at all, while keeping the bridge small. Fresh host queries need the link; retained-result use remains to design. The applet research leaned to it (its option B); all three debaters agreed. Part 2 has no Rec: it is a scope call only you make (DL-348 item 11).
- **Missing to decide:** Part 2 needs you. What 'in-app page host' means for applets; a size for full and lite editions.
- **Card:** `d6d0037d`.
- **Unblocks:** Wave 6: what an applet may read. Release waits on part 2: what "applets in full" includes.
- **Depends on:** [U2](#u2) — answered 2026-10-30: users choose shards and separate stores. Pinned reads 'over its project's artifacts' must work whichever stores hold them, without copying.
- **Depends on:** [P4](#p4) — pinned reads are fixed to one branch, taken from P4's artifact entry.
- **Shapes:** [A7](#a7), [A6](#a6), [A5](#a5), [A4](#a4)

<a id="a3"></a>
### A3 · Applet-local progress

- **Ruled (DL-749):** an offline applet keeps its activity state and progress in its own local store or graph on the device, never the project corpus. A crossword's filled cells and a flash-card activity's progress are local applet data, not hosted source changes.
- **Graph contract:** DL-466's graph requirements remain subject to DL-467's corrected edge meanings and audit boundary. DL-749 does not require ingesting activity progress into the project corpus or approve an arbitrary non-graph Hylla database. Design the applet-local identities, relationships and payload association together.
- **Authority:** running an applet, retaining its progress or linking its runtime to source grants no source access (DL-665). GDD, source/root-code changes and OpenUI UI changes require the connected desktop/server hosting the source; they never occur offline (DL-749).
- **Remaining design:** local-store shape; applet/save/revision identity; payload association; declared access; retention; restart/recovery; and migration compatibility. These are design and proof duties, not another graph-versus-file scope vote.
- **Audit:** preserve declared tracking of grants, calls and synchronization. Do not add an automatic auditing agent or copy superseded dependency-edge meanings from DL-466; DL-467 governs.
- **Lifecycle:** ending, keeping a result, saving and deleting remain separate (DL-682). No implicit discard or erasure policy follows from closing an applet.
- **Work home:** research-applet-offline-progress-2026-10-30; p-oai1 leads with r-oai2; orch confers before a new developer question. APPLET WAVE remains the programme home. This text is not implementation acceptance.
- **Unblocks:** a checked local-progress storage contract for applets.
- **Depends on:** [A1](#a1) runtime/source separation; [A4](#a4) reconnect design; [U1](#u1) applicable audit representation.
- **Separate question:** valv's vault ([K2](#k2)) storage contract is not decided by an applet-progress ruling.
- **Shapes:** [A4](#a4), [A5](#a5).

<a id="a4"></a>
### A4 · Applet progress synchronization

- **Ruled (DL-749):** desktop and phone may change the same applet progress offline. Progress syncs on reconnection. A genuine conflict prompts the user to choose; nothing is silently overwritten. Affected settings reflect on the other device, with another confirmation where the checked design says one is needed.
- **Scope:** synchronize applet-local activity progress, not hosted project-corpus data or development source. GDD, source/root-code and OpenUI UI changes need the connected host (DL-749). Offline board permissions remain separate: only Send queues; moves, edits, pins and archive need a connection (DL-649).
- **Storage boundary:** SQLite files do not merge (DL-301). Design change exchange and conflict detection at the applet-state boundary; copying database files is not reconciliation.
- **Settings boundary:** distinguish activity progress, declared applet preferences, device-local settings and host-owned settings (DL-362). Reflect only affected settings within their declared scope. Agent settings approval and reconnect confirmation are different contracts; neither implies a universal two-device handshake.
- **Retention and connection:** retain required local data under per-device controls; exchange changes while open rather than reload everything. Background sync defaults off and any opt-in depends on platform support (DL-635). Files/photos remain opt-in. Provide actual per-applet retention choices when applets exist (DL-670). Retained host-query results have their own pinned read/invalidation contract under [A2](#a2).
- **Correctness duties:** identify common revisions and competing changes; retain unresolved inputs; reject a stale choice when its inputs changed; make retries idempotent; survive disconnect/restart before and after a choice; and converge when another device reconnects. These duties are not runtime proof.
- **Design debate:** compare meaningful applet-specific conflict units, compatible changes versus reset, continued activity while a conflict waits, and consequential settings effects that need confirmation. A declared merge cannot silently decide a genuine conflict. Neither generic field merging nor whole-save selection is assumed correct.
- **Prototype:** [A0](#a0)'s three-form comparison precedes the applet design session (DL-682). Its single-writer assumption is illustrative, not policy; the comparison must honor both permitted writers under DL-749.
- **Not compliant alternatives:** a universal owner-only writer rule, live-only saving, and silent last-writer-wins cannot replace DL-749's requirements.
- **Work home:** research-applet-offline-progress-2026-10-30; p-oai1 and r-oai2 reconcile rulings, ledger and current code, then confer with orch. Ask only genuine surviving product decisions on one new card. No repeated offline-source or permitted-writers question.
- **Card:** `6015ec56`.
- **Unblocks:** checked applet reconnect, conflict and confirmation design before implementation.
- **Depends on:** [A2](#a2) declared reads and retention; [A3](#a3) applet-local state; [A5](#a5) declared settings and runtime boundary.
- **Shapes:** none

<a id="a5"></a>
### A5 · Applet settings, hosting, sharing

- **In short:** What is asked: accept the five-part bundle (applet settings home, one way to run applets, close the any-file asset hole, share by git with the trust prompt, no in-app gallery), or change one part?
  - Five applet choices in one bundle. 'ok' accepts all five.
  - Part 1, settings: the applet's manifest lists the settings it needs. The list can travel in git in the applet's .hylla/ folder. Hylla imports it into desktop settings.db for that project (research AS6, lean C). Live phone setting changes use the link. Project and applet settings are retained under the user's choices; this proposal does not choose a raw settings.db mirror or independent declaration authority.
  - Part 2, running: one way to run an applet, the same on phone and Mac: a private address inside Hylla, shown in a sealed frame.
  - Part 3, safety fix: today the Mac app may load ANY file on disk (`assetProtocol.scope: ["**"]`, tauri.conf.json). An applet could read your files. Narrow it. Needed in every option.
  - Part 4, sharing: an applet travels by git; opening it raises 'do you trust this source?' (DL-420).
  - Part 5: no in-app gallery (App Store rule 4.7.4).
  - Example: you give a friend your crossword by pushing its repo; they clone it, Hylla asks if they trust it, then runs it.
- **Words used:**
  - *settings.db*: The proposed host authority for project and applet declarations and settings. Retained settings follow device/project choices; the storage and sync mechanism is not selected here.
  - *.hylla/ folder*: a folder in git inside a project that carries its declarations (DL-465).
  - *preview tab*: today's Mac tab that shows a web page from a local dev server.
  - *DL-437 item 4*: a Mac applet may do more than a phone applet, but may sync with the phone only in ways the phone's rules allow.
  - *P8*: a separate question: may a project's .hylla/ folder also carry applet manifests? Today's list is workflows, skills, agent definitions, prompt groups, taxonomies, lagom policies and project defaults (DL-465 item 2, widened by DL-491 item 4).
  - *scheme and frame*: Applet files are served from a private address inside Hylla (like applet://crossword/...) into a sealed box (a sandboxed frame) in Hylla's one window. No server, no network (card d6d0037d).
  - *asset address (asset protocol)*: How the Mac app loads local files into its window; today it may load every file on disk.
  - *trust prompt*: Hylla's 'do you trust this source?' ask before opening anything that could carry harm (DL-420).
  - *App Store rule 4.7.4*: Apple requires an app that offers such mini-apps to keep an index of them; 4.7.5 adds an age mechanism. A gallery or sharing between people brings indexing, moderation and age rules (card 6015ec56).
- **Code:** `assetProtocol.scope: ["**"]` ([tauri.conf.json](app/src-tauri/tauri.conf.json)).
- **Options:** **a** accept all five parts · **b** change part 1: settings live in one place only; either settings.db or .hylla/ · **c** change part 2: Mac-only applets may also run in the Mac's preview tab, from a test web server on your Mac (a local dev server) · **d** change parts 4-5: in-app sharing or a gallery.
  - *Means (a, Rec):* All five parts as in the In short: settings listed in the manifest and imported into settings.db; one private address and sealed frame on both devices; the app's access to files on disk narrowed; share by git with the trust prompt; no gallery.
  - *Costs (a):* Settings: medium (import the list from .hylla/). Running: medium (this is the work of building the private address and sealed frame). The file-access fix is needed in every option.
  - *Opens or blocks (a):* One way to run means one rule set to test (DL-437 item 2). The settings list travels in .hylla/ only if you say yes to applet manifests in P8.
  - *Means (b):* Change part 1. settings.db only: authoritative project/applet list and values live on the desktop. .hylla/ only: declarations travel in git with the applet. Either choice preserves the distinct local preferences and settings needed by user-marked offline applets; neither mirrors a desktop database.
  - *Costs (b):* Small each.
  - *Opens or blocks (b):* settings.db only: settings do not travel with the applet's source. .hylla/ only: adds to DL-465's list, which names no applet settings today.
  - *Means (c):* Change part 2: a Mac-only applet with its own server program (a backend) runs in the preview tab.
  - *Costs (c):* Small.
  - *Opens or blocks (c):* A second, weaker way to run applets, which DL-437 item 4 must still guard.
  - *Means (d):* Change parts 4-5: pass applets between people inside Hylla.
  - *Costs (d):* Large; needs identity across people.
  - *Opens or blocks (d):* Brings Apple's index, moderation and age rules (4.7.4, 4.7.5); research says not proven safe.
- **Rec: a.** Accept all five: settings named in the manifest, values in the project's settings ([P8](#p8)); one private address and sealed frame on phone and desktop; narrow the file access; share by git behind the trust prompt; no in-app gallery (App Store 4.7.4). All three planning agents agree.
  - *Why:* each part is the smallest safe choice: one run mechanism to test (DL-437 item 2), the file-access hazard closed, sharing through git that already exists, and no App Store gallery risk (4.7.4).
- **Missing to decide:** DL-437 lists applet sharing as open for the applet session, so part 4 may be decided there.
- **Card:** `d6d0037d`.
- **Unblocks:** Wave 6: applet settings, one way to run applets, and sharing by git.
- **Depends on:** [A2](#a2) — A2 part 2 asks whether applets' own settings are MVP; part 1 here decides where they live.
- **Depends on:** [S9](#s9) — S9's Rec (no in-app applet sharing at MVP; share by git) answers parts 4-5.
- **Shapes:** [B19](#b19)

<a id="a6"></a>
### A6 · The applet-session list

- **In short:** What is asked: park the open applet-design questions until a real-iPhone probe has run, or decide some of them now?
  - Decide now, or park until the device probe has run? Rec: park.
  - DL-437 left these open for the applet design session. Research gives short options (card d6d0037d).
  - If you park: nothing is decided now; the probe runs on a real iPhone first.
  - The open questions, each a short choice:
    1. Backend limit: accept 'applet logic runs in its sealed frame, data only through Hylla's calls, no server on the phone'? yes / no.
    2. First calls: which Hylla calls applets get first: storage only / storage + notify / storage + notify + corpus read.
    3. Network: may an applet reach the internet? never / only hosts it declares.
    4. WebAssembly (fast compiled code in a page, e.g. a chess engine): yes / no.
    5. iOS floor: oldest iPhone software supported: stay 15.0 / raise to 16.4 (16.4 makes Python possible).
    6. Python (Pyodide, 6-15 MB): never / later / MVP.
    7. App Review: ask Apple first / submit and explain in the review notes.
    8. Frame origin: how applets are kept apart in the browser: one sealed frame with storage through Hylla / one web origin per applet.
    9. Examples: bundled in the app / synced from the Mac.
    10. Full and lite editions: MVP / after.
    11. Pencil: web pointer events only / a native Swift plugin (DL-340 item 2).
- **Words used:**
  - *device probe*: A test on a real iPhone: load a sealed applet box from Hylla's private address on iOS 15, 16.4 and current; start a background worker; load and time a small WebAssembly module; send a request and read the reply (card d6d0037d).
  - *WebAssembly*: Fast compiled code that runs inside a web page; how an applet could run a chess engine.
  - *Tauri 2.12.0*: The app framework Hylla is built on. The applet research read version 2.11.5; the app now pins 2.12.0, so its findings need re-checking.
  - *Pyodide*: Python that runs in a web page; 6-15 MB and needs iOS 16.4+.
- **Options:** **a** park for the applet session; run the device probe first · **b** decide some now.
  - *Means (a, Rec):* Nothing decided now. The probe runs, on Tauri 2.12.0, then you and the orchestrator hold the design session. Applets are Wave 6 in the build order.
  - *Costs (a):* None now.
  - *Opens or blocks (a):* Decisions are made on measured facts from a real device.
  - *Means (b):* Answer any numbered line in the In short above, today.
  - *Costs (b):* Your time now; each is small to rule.
  - *Opens or blocks (b):* Raising the floor to 16.4 makes Python-in-the-frame possible. Network access widens what the phone rules must test (DL-437 item 2).
- **Rec: a.** Park it for the applet session; run the device probe first, again on Tauri 2.12.0. All three planning agents agree. Answer only a lean you think wrong.
  - *Why:* Several answers depend on what an iPhone actually allows (worker, WebAssembly timing, isolation), which nobody has run. The research also used an older Tauri, so its findings are not re-proven at 2.12.0.
- **Missing to decide:** No probe has been run.
- **Card:** `d6d0037d`.
- **Unblocks:** Wave 6: the applet session, after the real-iPhone test.
- **Depends on:** [A2](#a2) — item 2 (first calls) re-asks A2 part 1, and item 10 (full and lite) is A2 part 2; answer them once, in A2.
- **Depends on:** [B19](#b19) — the same markup machinery serves applets (DL-571); item 11 (Pencil) is the native-markup question B19's probes (DL-585) answer.
- **Depends on:** [A7](#a7) — A7 unblocks the applet design.
- **Depends on:** [K8](#k8) — valv is not a network gate (DL-624 item 4), so item 3's 'only hosts it declares' needs another gate.
- **Note:** item 5's iOS floor applies to the whole phone app, not only applets ([T2](#t2), [T6](#t6), [T10](#t10), [K11](#k11)).
- **Shapes:** none

<a id="a7"></a>
### A7 · AI from applets: one agent API, a tool builder, read-aloud, and Hylla's own mods

- **In short:** Your idea (2026-10-09, card "NOTE: all work drained and merged"): make AI easy to plug into anything in Hylla, above all applets. Not ruled yet. Plan it with the prototype.
  - **Read-aloud voice (prerelease):** connect an AI that reads and voices what you want. Click a section, or anything, and have it read to you. It works with the system screen reader, never instead of it.
  - **One easy local Hylla API for agents:** an applet calls an agent through Hylla's own plumbing, either:
    - a harness agent (a declared CLI command, as today), or
    - a **harness-less agent**: an OpenAI-compatible endpoint with Hylla's tools in-process (the route summaries already use, DL-478).
    - Both kinds take their address and model from Hylla's routing ([P13](#p13)); every model call that uses a valv secret leaves through valv (DL-622 item 1).
  - **The user defines it:** what tools, abilities and prompts each agent gets. Hylla enforces the declaration (hardcodes nothing).
  - **Source editing (DL-665):** an agent called by an applet may edit its originating source only under declared authority naming the source project and branch. Running the applet or attaching its card grants nothing. Runtime placement, board nesting and source-edit authority are separate.
  - **A tool builder:** users declare tools through the local Hylla API, so applets can build and call their own.
  - **Hylla mods:** the same plumbing powers Hylla's own customisation, like Claude Code mods and the DeepSeek harness plugins, built into Hylla.
- **Questions for the session:**
  1. Shape of the local API: the applet bridge only, or a local HTTP/IPC API too?
  2. What a tool declaration holds (name, input schema, what it may touch, audit) and who may run it (lagom gating).
  3. The voice: which text-to-speech (system voice first, a model voice by declaration?), and how it chooses what to read.
  4. Mods: what a mod may change (UI panes, hooks, prompts), where it lives (`.hylla/`?), and the trust prompt.
  5. What is MVP and what is after.
- **Ruled pieces it rests on:**
  - every agent is just a declared command (DL-417)
  - the direct OpenAI-compatible route (DL-478)
  - applets are projects (DL-343 item 3)
  - applets are MVP in full (DL-419 item 4)
  - lagom gating for spawned agents (SPEC INV-201, DL-197); the harness-less route calls Hylla's tools in-process, without lagom (DL-480 item 2)
  - nothing hardcoded (DL-402)
- **Screen reader today:**
  - Hylla's screens use standard ARIA roles and names. The app is a WebKit web view, so Apple's accessibility (VoiceOver) reads them.
  - Automated accessibility checks run on settings and phone pages.
  - A real VoiceOver pass over every surface has not been done; it is owed before release (Rule Zero item 2).
  - **Your rule (2026-10-09):** the screen reader must work on the desktop too. Apple's VoiceOver comes first. Hylla builds its own reader (the read-aloud voice above) only if Apple's doesn't work well. Decide at the prerelease review: card "PRERELEASE CHECKLIST ITEM: screen reader on desktop and phone…".
- **Unblocks:** applet design (A6), the agent API, Hylla mods.
- **Depends on:** [L3](#l3) — the harness-less route runs Hylla's tools in-process without lagom (DL-480 item 2), so an agent an applet calls would skip L3's reach check.
- **Depends on:** [O2](#o2) — your answer on O2 (DL-535 item 8) asks to link each idea to what it touches; the agent side panel overlaps the local agent API here.
- **Note:** an agent an applet calls needs an id ([I2](#i2)), a valv key mapping (DL-624 item 3 names 'applet') and an audit run ([U1](#u1), [U6](#u6)).
- **Shapes:** [A6](#a6)

---

<a id="sec-s"></a>
## S · Sharing, the bell, search, navigation

- **In short:** What is asked: context: sharing between your devices, the bell, search and Back (S1-S9).
  - This section is how your phone and Mac work together. NOT a choice.
  - It covers: which project each device is in (S1); open files on both (S2); the bell (S3); what tapping a bell item does (S4); Cmd+F (S5) and what it searches (S6); the project colour mark (S7); one Back (S8); which kinds of sharing are MVP (S9).
  - 9 decisions. Read S1 first: S2 and S4 rest on it. S8 (one way back) stands alone and comes before S4. S7 waits on P1.
  - Needs you: S6 (is 'all my projects' allowed in search).
  - Already ruled: every terminal is the Mac's, and phone and Mac both list and open them (DL-429). Open files are one list shared by phone and Mac (DL-456).
  - Your reason (card 4233791c): never 'send the wrong things to the wrong agents'.
  - Example: you tap a bell item from another project; S4 decides where you land.
- **Words used:**
  - *project / active project*: your 'where am I': a repo or folder you work in; the active one is what a device shows right now.
  - *bell*: the one icon that gathers what needs you.
  - *Cmd+F*: the find shortcut on the Mac.
  - *sharing*: three things: devices in step, people working together, applets.

<a id="s1"></a>
### S1 · Active project

- **In short:** What is asked: is your phone in the same project as your Mac, or does each device keep its own?
  - Which project is your phone 'in', and which is your Mac 'in'? The same one, or each its own?
  - Switching project moves that device's whole app: board, graph, file explorer, search, terminals.
  - Your reason (card 4233791c): so you never think you are in one project and 'send the wrong things to the wrong agents'.
  - Example: the Mac is in 'hylla'. You open the phone. Is it in 'hylla' too, or still in 'bage' where you left it?
  - Today: projects are terax 'spaces', and the phone keeps its own list in its own file, so the phone's projects are not even the Mac's.
  - Ruled nearby: a card you have open never disappears from under you (DL-426 item 1).
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *active project*: The project a device is showing right now.
  - *space*: Today's stand-in for a project: a named group of tabs from terax, kept per device.
  - *Mac: ● bage [Go] hint*: A line on the phone saying which project the Mac is in, with one tap to follow it.
- **Ruled:** nothing direct. "An open card never disappears" (DL-426 item 1).
- **Options:** **a** per device · **b** shared · **c** per device, phone follows the desktop on open unless busy.
  - **b** → changes [S4](#s4)
  - *Means (a, per device, never moves by itself, plus the hint, Rec):* Phone and Mac can be in different projects. Nothing switches unless you switch it. The phone shows where the Mac is.
  - *Costs (a):* Small: already how it works; add the hint and project labels.
  - *Opens or blocks (a):* Your wrong-agent risk is guarded per screen, and the hint shows the other screen. A bell tap moves only the device you tapped (S4).
  - *Means (b, shared, one active project for both):* Switching on the phone also switches the Mac.
  - *Costs (b):* Large: the Mac holds the active project and tells the phone; every surface reads it.
  - *Opens or blocks (b):* Guards wrong-agent best across devices, but your phone can move the Mac under you. Changes S4: a tap would move both devices.
  - *Means (c, per device; the phone follows the Mac when opened, unless you have a draft or an open card):* Open the phone and it jumps to the Mac's project, except when you were mid-typing.
  - *Costs (c):* Large: b's machinery plus a follow/unfollow state.
  - *Opens or blocks (c):* The earlier draft's Rec. Things can move without you asking.
- **Debaters:** Path and Person: a, plus `Mac: ● bage [Go]` on the phone. Foundation switched to that. The earlier draft had c.
- **Rec: a + the hint.** Each device keeps its own project, and nothing switches by itself. A switch moves that device's whole app: board, graph, explorer, search, terminals. The phone shows a line saying which project the Mac is in, with one tap to follow it (the hint).
  - *Why:* Nothing ever changes project on its own, so you always know where you are, and the hint still tells you where the Mac is. Path and Person argued a plus the hint; Foundation switched to it; the earlier draft had c.
- **Ruled, card caa15152 and DL-635:** The desktop owns the authoritative project data; each device's navigation stays its own. The phone keeps a full local board copy by default and syncs only changes while open; offline Send queues until reconnection. Per-device exclusions and lazy loading are options, not the default. Files and photos sync only by opt-in; omitted data needs a connection. This is not a requirement to replicate raw source or the corpus graph.
- **Card:** `8b5adad3`, `d53ad635`.
- **Unblocks:** Wave 3, front end: the projects panel, and each device's own active project.
- **Shapes:** [S2](#s2), [S4](#s4), [T5](#t5), [I6](#i6), [B11](#b11)

<a id="s2"></a>
### S2 · Open files across devices

- **In short:** What is asked: how do open files stay the same on phone and Mac, and who wins when both type?
  - Ruled: open files are one list shared by both; an edit on one shows on the other at once, as terminals already do (DL-456 item 6).
  - Example: you open PLANNING.md on the Mac, then pick up the phone. It shows the same file, and your typing on the phone appears on the Mac.
  - Today: each device keeps its own tabs; nothing is shared but terminals.
  - If left alone: DL-456 item 6 stays unmet.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *mirror*: The Mac holds the real list; the phone shows a live copy and sends its actions to the Mac.
  - *control follows the typist*: Whoever is typing right now has control; the other side waits. Terminals already work this way (share.rs).
  - *CRDT*: A library that lets two people type in the same text at once and merges the result.
- **Ruled:** "one list shared by the desktop and the phone" (DL-456 item 6).
- **Options:** **a** the Mac holds the list, the phone mirrors it, the typist has control, grouped by project · **b** last keystroke wins · **c** a true merge (CRDT).
  - *Means (a, Rec):* One rule for terminals, files and cards. Files are grouped by project, the active project first.
  - *Costs (a):* Large: the Mac keeps open-file state and sends events; the editor goes through it.
  - *Opens or blocks (a):* Builds on the pipe terminals already use. Afterwards, keeping your half-typed card text on the Mac, so you can finish it on the phone (B9), becomes a medium job on the same pipe.
  - *Means (b):* Both edit freely; the last change replaces the other.
  - *Costs (b):* Smaller.
  - *Opens or blocks (b):* A fast typist on one device can overwrite the other.
  - *Means (c):* Both can type in one file at once.
  - *Costs (c):* Larger than large: needs a merge library (a CRDT), a new dependency that needs your approval (DL-382).
  - *Opens or blocks (c):* Could merge concurrent linked edits. It does not itself authorize source replication or offline development-file edits; that scope remains unresolved. Offline applet saves and queued board Send are required separately.
- **Rec: a.** The Mac holds the list of open files; the phone shows a live copy; whoever is typing has control, as terminals do today (`share.rs`); files grouped by project, active project first. No merge library (a CRDT, a new dependency, DL-382). All three reviewers agree.
  - *Why:* It reuses a mechanism that already works for terminals, gives one rule across terminals, files and cards, and needs no new dependency. All three debaters agreed.
- **Link and retention boundary, card 7e976624:** retain project data across connections by default; reconcile only changes and label disconnected views possibly old. File/attachment sync is opt-in; raw source/corpus replication and offline development edits remain scope questions, not implied by retention. Lazy views are optional. Offline board Send queues for reconnect; live shared typing remains required. The host keeps development authority. Background sync defaults off and needs platform proof before an opt-in claim.
- **Card:** `74fca9e2` (archived; DL-456's source).
- **Unblocks:** Wave 6: open files shared between phone and Mac.
- **Depends on:** [T3](#t3) — 'typist has control' is DL-361; if T3 b replaces DL-361, the single rule splits.
- **Note:** DL-635 requires stale edits to be refused with text preserved, including [B9](#b9). Live draft conflict policy must obey that rule; typist control remains a proposal. [A4](#a4) has its own proposed applet conflict policy, so no single conflict rule is settled across all surfaces.
- **Shapes:** [B9](#b9)

<a id="s3"></a>
### S3 · The bell

- **In short:** What is asked: is every bell entry a stored graph node, or only board items; and should opening the bell still mark every notice read?
  - The bell is the one icon that gathers what needs you. What is it made of.
  - Ruled: a dot or count on the card, its column and the way into the board (DL-452 item 4), on Mac and phone (DL-403 item 12).
  - Ruled: DL-614 (kept, no hidden limit, Clear all), DL-604 (by the gear), DL-612 (phone dot).
  - Open: opening the bell marks every notice read (NotificationBell.tsx).
  - Example: an agent asks a question on the bage board while you are in hylla. Does that ask live as a node you can trace back, or just as a row in memory?
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *node*: A stored item in a graph you can walk to its cause.
  - *terminal notice*: A heads-up from a terminal: a long command finished, Claude Code asks something (card 4ddd4ca6).
  - *embedding*: A number fingerprint of text so it can be searched by meaning; board items get one only once you turn board embeddings on (off by default, DL-531 item 6).
  - *system board*: A board of Hylla's own, for notices that belong to no project (DL-450 item 4, via research).
- **Ruled:** marks on the card, column and way in (DL-452 item 4); desktop and phone (DL-403 item 12).
- **Ruled since:**
  - A new comment notifies like any normal app: a badge on the card and an alert. An escalated comment moves the card back to the top (DL-546 item 5).
  - Phone alerts go through Apple push (APNs) and ntfy both, until the gates pass; a push carries only "A card needs you" plus the card id, never card text (DL-549 items 3-4).
- **Built:**
  - Comments notify like questions; escalation re-tops a card.
  - Comment notices skip archived cards; escalating an archived card is refused (`EscalateArchived`, [card.rs](crates/hylla-mcp/src/tools/card.rs)); escalation has its own re-top sort key.
  - An open card marks a newly arrived comment "New" (a test in `KanbanCardDetail.test.tsx`).
  - Not found: bell rows starting "Comment ·" or "Question ·"; your own comments notifying no one; a push scrolling to the comment. Do not count these as built.
- **Code:** opening calls `markAllRead()` ([NotificationBell.tsx](app/src/modules/agents/components/NotificationBell.tsx)).
- **Options:** **a** every entry a stored node · **b** terminal notices stay on the Mac, with no limit and a project label; board items as nodes · **c** fix the two bugs now, board items as nodes, count terminal notices, then pick a or b.
  - *Means (c, Rec):* Remove mark-all-read now (the cap is gone, DL-614). Board items in the bell are graph nodes. Count how many terminal notices really occur, then pick a or b. A board the bell cannot read is named, never skipped.
  - *Costs (c):* The fixes are small; the rest waits on a count.
  - *Opens or blocks (c):* The silent loss stops at once.
  - *Means (a):* Terminal notices too become nodes you can walk back to their cause.
  - *Costs (a):* Large; each node may also cost an embedding.
  - *Opens or blocks (a):* Same list on every device. Needs a system board for notices that belong to no project.
  - *Means (b):* Terminal notices stay on the Mac, with no cap and a project label.
  - *Costs (b):* Smaller.
  - *Opens or blocks (b):* Terminal notices are not traceable in the graph.
- **Debaters:** Path: b. Foundation switched to b (every node would also cost an embedding). Person: a, after measuring; merge per terminal if heavy.
- **Rec: c.** Remove the mark-all-read on open now (the cap is gone, DL-614); board items as nodes; count terminal notices (card `4ddd4ca6`), then pick a or b. A board the bell cannot read is named.
  - *Why:* Fix the silent loss now; choose a or b once the real number of terminal notices is known. Path argued b; Foundation switched to b because every node would also cost an embedding; Person argued a after measuring. Tillsyn's global panel also named any project it skipped.
- **Tillsyn:** a global panel that switched project and named skipped projects (Tillsyn D5).
- **Missing to decide:** Not decided: is 'read' per person (read on phone = read on Mac) or per device. How the bell gathers across many boards depends on B1 (whether each project gets its own board file). Terminal notices have never been proven on a real run (card 4ddd4ca6).
- **Card:** `8b5adad3`.
- **Unblocks:** Wave 4: the bell.
- **Depends on:** [B20](#b20) — subscriptions, declared event types and device preferences decide which notices arrive; grouping must preserve event identity and counts.
- **Depends on:** [T8](#t8) — the 'command went silent' notice (DL-448) is a new terminal notice pushed to the phone; the Rec counts terminal notices before it picks a or b.
- **Depends on:** [B14](#b14) — board embeddings are off by default (DL-531 item 6); option a's 'each node costs an embedding' and Foundation's switch to b predate that.
- **Depends on:** DL-625 item 5 — the phone's link banner and its notifications-off banner stay separate; only one can be dismissed.
- **Shapes:** none

<a id="s4"></a>
### S4 · What a bell tap or a result does

- **In short:** What is asked: when you tap a bell item or a result from another project, does that device switch project and open it, with one Back to return?
  - Your words (card 4233791c): clicking 'navs you to that project'.
  - Example: you are in hylla on the phone and tap 'bage: question waiting'. The phone switches to bage and opens that card inside the bage board. One Back returns you to hylla.
  - It moves only the device you tapped on (see S1).
  - Today a terminal notice already switches to that terminal's space first (open.ts, activateTerminal).
- **Words used:**
  - *open in place*: Open the item where it normally lives: a card in its board, a file in the editor.
  - *one Back*: A single Back step undoes the whole jump (built on S8).
- **Ruled:** your words: clicking "navs you to that project" (card `4233791c`).
- **Options:** **a** switch that device, open in place, one Back returns · **b** open without switching · **c** ask first · **d** only terminals and projects switch.
  - *Means (a, Rec):* As in the example.
  - *Costs (a):* Medium, built on the one way back (S8).
  - *Opens or blocks (a):* Grows today's terminal behaviour into one rule for everything.
  - *Means (b):* You see the bage card but stay in hylla.
  - *Costs (b):* Smaller.
  - *Opens or blocks (b):* Risks the mix-up you wanted to avoid: hylla's terminals beside a bage card.
  - *Means (c):* A prompt before every switch.
  - *Costs (c):* Small.
  - *Opens or blocks (c):* An extra step on every tap.
  - *Means (d):* The two cases you named switch; cards, files and nodes open without switching.
  - *Costs (d):* Small.
  - *Opens or blocks (d):* Two rules to learn instead of one.
- **Rec: a.** Switch that device to the item's project, open it in place; one Back returns. All three planning agents agree.
  - *Why:* It is what you asked for, it is one rule, and one Back undoes it. Tillsyn did the same: opening a notice in another project switched project and opened the card.
- **Missing to decide:** Not settled: if the tap would replace a card you have open, does DL-426 item 2's 'ask in a modal' apply to your own tap.
- **Card:** `4233791c`.
- **Unblocks:** Wave 4: what a tap on a bell item or a search result does.
- **Shapes:** [B12](#b12), [A1](#a1)

<a id="s5"></a>
### S5 · Cmd+F

- **In short:** What is asked: what does Cmd+F open: one search box with visible chips (Files first), find-in-this-tab first, or two behaviours by place?
  - Today: Cmd+F = 'Find in tab'. Cmd+Shift+F = 'Search files'. Cmd+P = the command box. Cmd+Shift+P = 'Find in files', meaning the text inside files.
  - In the command box, a hidden first character changes what it searches: '>' = command history, '#' = text in files, '?' = help. You have to remember them.
  - Proposal: one search box with visible buttons (chips) for what you look for: This tab · Files · Text · Terminals · Projects · Cards · Graph.
  - Your words (card 4233791c): 'with a cmd + f, click terminal session instead of file, and it filters and takes the whole app moves to that project'.
  - Example: Cmd+F, tap 'Terminals', type 'bage', pick one, and the app moves to that terminal's project.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *chip*: A small visible button that picks the kind of thing to search.
  - *Files vs Text*: Files = search file names (today 'Search files', Cmd+Shift+F). Text = search the words inside files (today '#' in the command box, or 'Find in files', Cmd+Shift+P).
  - *This tab*: Find inside what you are looking at now: the open file or terminal.
- **Code:** Cmd+F is "Find in tab" ([shortcuts.ts](app/src/modules/shortcuts/shortcuts.ts)); hidden `>` `#` `?` prefixes ([mode.ts](app/src/modules/command-palette/lib/mode.ts)).
- **Options:** **a** one box, visible chips: This tab · Files · Text · Terminals · Projects · Cards · Graph; Files first · **b** the same, "This tab" first when focus was in a terminal or editor · **c** in a terminal or editor Cmd+F finds in that text; elsewhere it opens the box · **d** Cmd+F stays 'Find in tab'; the box goes on another key.
  - *Means (a, Rec):* Cmd+F always opens the box on Files.
  - *Costs (a):* Medium: rebind keys, add the chips and new sources.
  - *Opens or blocks (a):* Replaces hidden prefixes with things you can see. Keys stay user-editable.
  - *Means (b):* Inside a file, Cmd+F starts by finding in that file, as most apps do.
  - *Costs (b):* Medium, same as a.
  - *Opens or blocks (b):* Keeps the platform habit.
  - *Means (c, in a terminal or editor Cmd+F finds in that text; elsewhere it opens the box):* Two behaviours by place.
  - *Costs (c):* Medium.
  - *Opens or blocks (c):* Offered to the debaters but not to you before.
  - *Means (d, Cmd+F stays 'Find in tab'; the box goes on another key):* Nothing changes for Cmd+F.
  - *Costs (d):* Small to medium.
  - *Opens or blocks (d):* Does not match your words naming Cmd+F.
- **Debaters:** Foundation, Path: a. Person: b (keeps the platform habit).
- **Rec: a.** Cmd+F always opens one search box on Files, with visible buttons (chips) for what to search. You can change the keys. **Not proven:** that finding inside a terminal fits in the same box.
  - *Why:* Visible chips replace prefixes you must remember (Rule Zero), and a matches your words. Foundation and Path argued a; Person argued b to keep the platform habit. No reason is written for a over b beyond that.
- **Missing to decide:** Not proven: that finding inside a terminal fits the shared box. Which folders it searches is S6.
- **Card:** `4233791c`.
- **Unblocks:** Wave 4: Cmd+F, with chips and a scope line.
- **Depends on:** [B15](#b15) — B15 rules the one search call: code joins only by its chip (DL-336 item 2), keyword only while embeddings are off (DL-531 item 5).
- **Depends on:** [T1](#t1) — the Terminals chip needs each terminal's name and project, which T1 a adds.
- **Shapes:** none

<a id="s6"></a>
### S6 · Search scope

- **In short:** What is asked: which folders does search look in, and may Widen reach 'all my projects'?
  - Your words (card 4233791c): 'cmd f for file works based on the project and dir the app is currently in, not EVERYTHING ... which would basically include the whole system!'
  - DL-462 item 4 says, in brackets, '(the current project and folder, never the whole system)', but also says scope is 'decided with the projects planning'.
  - Bug today: with no terminal open, search falls back to your whole home folder (useWorkspaceCwd.ts).
  - Example: you are in hylla, looking at app/src. A line reads 'Searching ● hylla › app/src [Widen]'. Widen goes to the whole hylla project, then to all your projects.
  - Needs you: is the bracket a ruling? Is 'all my projects' allowed, or is that 'the whole system'?
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *explorer's folder*: The folder shown in the file sidebar right now.
  - *HOME*: Your whole user folder on the Mac, with all your other files.
  - *Widen*: A button that makes the search one step bigger: folder, then project, then all your declared projects.
- **Ruled, ambiguous:** "(the current project and folder, never the whole system)" (DL-462 item 4).
- **Ruled since (DL-521 items 4-5):** phone search covers the branch or folder you are in by default; widening is always deliberate; it filters from one letter, fuzzy by default. This supports Rec a.
- **Ruled DL-573 items 1 and 2** (card ff77594c): file search has no 50,000-item cap; any limit is a setting shown where the search is (item 2).
- **Code:** `explorerRoot` falls back to HOME ([useWorkspaceCwd.ts](app/src/modules/tabs/lib/useWorkspaceCwd.ts)).
- **Options:** **a** the explorer's folder, default the project root, never HOME, with a scope line and Widen · **b** the active terminal's folder (today) · **c** the project root only · **w-yes** Widen may reach all your declared projects · **w-no** Widen stops at the project.
  - *Means (a, Rec):* As in the example.
  - *Costs (a):* Small to medium.
  - *Opens or blocks (a):* You always see what is searched; it never reaches the whole machine.
  - *Means (b):* Today's way.
  - *Costs (b):* None.
  - *Opens or blocks (b):* The scope changes as you click between terminals, and falls back to HOME.
  - *Means (c):* Always the whole project.
  - *Costs (c):* Small.
  - *Opens or blocks (c):* No folder-level search.
  - *Means (w-yes, Rec):* The last Widen step searches all your declared projects, never HOME or the whole Mac.
  - *Costs (w-yes):* One more Widen step to build; not sized.
  - *Opens or blocks (w-yes):* Reads 'all my projects' as not 'the whole system', so it needs your yes against DL-462 item 4's bracket.
  - *Means (w-no):* Widen goes folder → project, and no further.
  - *Costs (w-no):* None.
  - *Opens or blocks (w-no):* Keeps the bracket's 'current project' word for word. No search across projects.
- **Rec: a + w-yes.** Search the folder shown in the file sidebar, starting at the project's top folder, never your whole home folder; one line "Searching ● hylla › app/src [Widen]"; Widen goes folder → project → all your declared projects. All three reviewers agree. **Needs you:** is DL-462's bracket a ruling, and is "all my projects" allowed (w-yes or w-no)?
  - *Why:* It matches your words, removes the HOME fallback, and makes the scope visible. All three debaters agreed. Tillsyn searched one project by default with cross-project opt-in, but had no folder scope.
- **Tillsyn:** one project by default; cross-project opt-in (Tillsyn D6).
- **Missing to decide:** Not designed: what happens when no project is open (research suggests asking you).
- **Card:** `4233791c`.
- **Unblocks:** Wave 4: which folders search looks in, and the Widen button.
- **Shapes:** [S5](#s5), [U7](#u7)

<a id="s7"></a>
### S7 · The project marker

- **In short:** What is asked: how is a project's colour mark stored: a theme palette slot with the project, a per-device colour, or a raw colour?
  - The colour mark shows which project you are in. How is it stored?
  - Today: eight colours are fixed in code (SPACE_COLORS); a space stores which of the eight it uses.
  - Rec: store a colour slot with the project; your theme draws the real colour, checked for contrast; the project name always sits beside it.
  - Shown in: headers, project list, bell rows, search line, terminal names, board path line, Send buttons.
  - Example: hylla is slot 3. On the phone and the Mac it is the same colour in your theme, with 'hylla' written next to it.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *palette slot*: A numbered place in the theme's colour list, not a fixed colour.
  - *contrast check*: A test that the colour is readable against its background.
- **Code:** `SPACE_COLORS`, eight compiled hues ([spaceColor.ts](app/src/modules/spaces/lib/spaceColor.ts)); `SpaceMeta.color` is already a slot index.
- **Options:** **a** a palette slot stored with the project, drawn by the theme · **b** each device picks the colour · **c** a raw colour on the project.
  - *Means (a, Rec):* As in the example.
  - *Costs (a):* Small to medium: theme palette, contrast test, shown in 6-8 places.
  - *Opens or blocks (a):* Same project looks the same everywhere; colour never stands alone.
  - *Means (b):* Read from DL-419 item 5: visual settings belong to each device.
  - *Costs (b):* Small.
  - *Opens or blocks (b):* The same project could look different on phone and Mac.
  - *Means (c):* Free-text colour, as Tillsyn did.
  - *Costs (c):* Small.
  - *Opens or blocks (c):* No contrast check; a theme cannot restyle it.
- **Rec: a.** The project stores a numbered colour place (a palette slot); your theme draws the real colour, checked for contrast; the name always beside it. Shown in headers, project list, bell rows, search line, terminal names, board path line, Send buttons. All three reviewers agree.
  - *Why:* One project looks the same on every device, stays readable in every theme, and never relies on colour alone. All three debaters agreed.
- **Tillsyn:** free-text colour, no contrast check (Tillsyn D8).
- **Missing to decide:** Not decided: whether you can edit or add palette colours (as DL-452 item 2 allows for cards); leaving eight fixed colours in code may break 'hardcodes nothing'.
- **Card:** `d53ad635`.
- **Unblocks:** Wave 3, front end: the project marker (`Mac: ● bage [Go]`).
- **Depends on:** [V3](#v3) — colours are theme variables and your own values win; that supports an answer to the open 'can you edit palette colours'.
- **Depends on:** [T4](#t4) — the marker goes into terminal names; T4's open risk is the width of a two-name row on the phone.
- **Shapes:** [I6](#i6)

<a id="s8"></a>
### S8 · One way back

- **In short:** What is asked: replace today's four Back mechanisms with one per-device history?
  - How Back works everywhere.
  - Ruled: Back returns to the same column and scroll spot (DL-460 item 3); on the phone Back does not close a file (DL-456 item 5).
  - Today there are four separate Back mechanisms (back.ts, questionLink.ts, terminalLink.ts, offerWayBack in open.ts) that can disagree.
  - Example: open a card, then its file, then a terminal. Back steps terminal → file → card → board, in that order, every time.
  - If left alone: each new screen adds a fifth way back.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *nav store*: One list per device of where you have been; opening something adds to it, Back steps one back.
  - *router library*: An outside package that manages screens by web-style addresses.
- **Ruled:** Back keeps column and scroll (DL-460 item 3); phone Back is not close (DL-456 item 5).
- **Code:** four ways back: [back.ts](app/src/lib/back.ts), `questionLink.ts`, `terminalLink.ts`, `offerWayBack` ([open.ts](app/src/modules/notices/open.ts)).
- **Rec: one nav store per device.** Each device keeps one list of where you have been (the nav store). Opening anything adds it to the top of the list (a push). Back takes the top one off and returns you to the one below (a pop). Built in the lane that opens cards inside the board (DL-460). All three reviewers agree.
  - *Means (one nav store per device, Rec):* Replace the four with one. Built in the card-in-board lane (DL-460).
  - *Costs (rec):* Medium, in Wave 1.
  - *Opens or blocks (rec):* S4's 'one Back' rests on it. DL-456 item 5 and DL-460 item 3 become rules of this one store.
  - *Means (a router library):* Screens get addresses managed by a library.
  - *Costs (router):* Large: a new dependency needing your approval (DL-382), and every surface reworked.
  - *Opens or blocks (router):* Not needed for one window.
  - *Means (fix the four one by one):* Keep them, patch each.
  - *Costs (fix four):* Small each.
  - *Opens or blocks (fix four):* Four mechanisms that can still disagree.
  - *Why:* One rule for Back means it behaves the same after a card, file, terminal or project switch, and it removes four pieces of code. All three debaters agreed.
- **Missing to decide:** Not decided: whether the history survives an app restart, and whether a project switch is itself a Back step.
- **Card:** `8b5adad3`.
- **Unblocks:** Wave 1, front-end lane 1: one Back history per device.
- **Depends on:** [Q3](#q3) — Q3 lists the nav store as its own front-end lane and says the card already opens in the board; say whether the nav store landed with it.
- **Shapes:** [S4](#s4)

<a id="s9"></a>
### S9 · Which sharing is MVP (board Q10 c)

- **In short:** What is asked: which sharing is MVP: phone-Mac now, teammates only by git and .hylla/, no in-app applet sharing?
  - 'Sharing' means three different things:
  - 1 Your phone and Mac show the same state.
  - 2 A teammate gets a project.
  - 3 Your applet reaches another person.
  - Ruled: phone–Mac sharing is MVP (DL-429, DL-456). A project shares its declarations through a tracked .hylla/ folder (DL-465).
  - Asked on the board as Q10 c (card 638fd7cd): 'is sharing project settings with a team after MVP? My rec: yes, after MVP; MVP has one operator.'
  - Example: a teammate clones the hylla repo and gets its .hylla/ workflows. They do not get your board or your usage data.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *.hylla/ declarations*: Workflows, agent definitions, prompt groups, taxonomies and lagom policies kept in git with a project (DL-465 item 2).
  - *App Store rule 4.7.4*: Apple's requirement to index mini-apps an app offers; sharing applets between people brings it, plus moderation and age rules.
- **Ruled:** a project shares declarations through `.hylla/` (DL-465).
- **Options:** **a** devices share now; people share only by git and .hylla/; no applet sharing in MVP · **b** also an in-app way to share with people · **c** also in-app applet sharing.
  - *Means (a, Rec):* Phone and Mac share live now. Teammates clone the repo. No in-app sending of projects or applets.
  - *Costs (a):* Nothing extra beyond work already ruled.
  - *Opens or blocks (a):* No identity across people needed for MVP.
  - *Means (b):* Send a project to a teammate inside Hylla.
  - *Costs (b):* Large: needs identity across people.
  - *Opens or blocks (b):* Goes beyond 'MVP has one operator'.
  - *Means (c):* Pass an applet to someone inside Hylla.
  - *Costs (c):* Large.
  - *Opens or blocks (c):* Brings App Store 4.7.4 work; overlaps A5 part 4.
- **Rec: a.** Your phone and Mac share now · a teammate gets a project only by cloning its repo, with its `.hylla/` folder · no applet sharing in MVP. All three reviewers agree.
  - *Why:* DL-465 already rules that .hylla/ carries a project's declarations, and in-app applet sharing brings App Store risk. All three debaters agreed.
- **Missing to decide:** Not designed: what exactly a teammate's copy includes (DL-301 says only that they re-ingest and usage data is personal). No reader of project settings in .hylla/ is built yet (P7).
- **Team and hosted-service discussion:** the git-only option above is a recommendation, not a ruling that excludes native team communication. Discuss these choices without delaying local graph, SQLite or GDD work:
  1. **Hosted corpus first:** identify the hosted database/provider requirements and the schema translation or migration needed between local and hosted stores. Preserve identity, temporal windows, edges and retrieval semantics. Stock SQLite remains the local requirement; no hosted engine or replacement adapter is selected here. Claims about scale need measurements.
  2. **Then team communication:** compare Slack/Jira integrations with native cross-Hylla board communication. Compare a tailnet-based team with an optional Hylla-operated relay that does not require contributors to join a tailnet. Neither route is selected.
  3. **Private board traffic:** any proposed Hylla-operated relay must be open source and end-to-end encrypted so Hylla cannot read the private content. Design membership, key distribution and removal, offline delivery, metadata exposure and abuse handling before claiming that property. Public or organization corpus RAG and its auth/metering service are separate trust and data flows.
  4. **Access and cost:** iOS and teams are intended to be free. Decide any large-team hosting limits and cost policy before launch; no surprise free-to-paid cliff. Do not restore a paid-mobile or paid-team-creator model from older proposals.
  5. **Prototype:** show these as unresolved choices, with private-board and hosted-corpus flows kept separate. Include a teammate joining without a tailnet as a candidate journey, not a working feature. Cross-person MVP scope still needs a ruling.
  6. **User-controlled development host (DL-671):** plan desktop/iOS clients connecting to a VM or server the user rents and controls, running Hylla and the repo. Build it later than the current phone-copy lane; it blocks no current work. Reconsider whether it belongs in MVP in the full planning/prototype session and before release—not a settled post-MVP deferral. Prerelease item: “remote development host — in MVP or not? (DL-671)”. Hylla Inc never provisions remote execution servers for users. Keep this execution host separate from an optional private-board relay and hosted corpus/RAG/auth/metering.
  7. **Host journey for the full prototype session (DL-671):** show the unresolved MVP-versus-later choice beside initial retained-data transfer, change-only reconnect, offline queued Send with confirmation, and stale-edit refusal with text kept. Mark remote-host execution as proposed, not available. Decide remote delivery/read notice destinations through the receipts discussion. Host access, trust, pairing and protocol compatibility need design and real-host proof; this walkthrough requirement is not a rendered-prototype or implementation claim.
- **Discussion card:** `f34fccbb` — receipts, teams and hosted-service questions; the prerelease checklist holds the release-policy review. Historical source provenance is on that card, not an implementation claim.
- **Card:** `638fd7cd` c.
- **Unblocks:** the sharing-scope decision; the git-only recommendation above is not a settled team boundary.
- **Shapes:** [A5](#a5)

---

<a id="sec-q"></a>
## Q · Code quality

- **In short:** What is asked: context: code quality; duplicate code and how to stop and clean it (Q1-Q5).
  - This section is about code built twice, and tests that lie. NOT a choice.
  - Why: a review found about 90 places where the same job was built twice (card 062d9b15).
  - Q1: must a lane look for existing code first, with a check? Read it first.
  - Q2: which clean-ups go before the big board-and-projects build (follows Q1).
  - Q3: front-end clean-ups, as their own lanes or inside the board lane.
  - Q4: show the duplicate findings as board cards.
  - Q5: tests that print SKIP but count as passed.
  - None needs you; the Recs can be accepted with 'ok'. The orchestrator may rule Q3 and Q5 (DL-337 item 10).
  - **Q1 and Q2 are answered**: you chose the Recs on board card Q35 (A-yes + B-narrow, 2026-10-04).
- **Ruled since, for every lane:**
  - Reuse the existing solution. If a better way exists, STOP and ask; with your yes, move every use in one change (DL-546 item 3).
  - Retire, shrink or replace tooling; then break it, confirm, harden, simplest best practice first (DL-543 items 4-5).
  - Each lane replaces stand-ins in its area with real integration tests, and shows before and after (DL-546 item 4).
  - Speed is proven by counted work (rows written, SQL statements) at n, 2n and 4n, with 5-10 paired runs; time is shown, never gated (DL-547).
  - Same or better, never a regression, with a before-capture to compare (DL-548 item 1). Hylla becomes the duplicate finder once it is fast; graphify until then (DL-548 item 3).
- **New open cards (research teams):**
  - **c305a1be** (closed 2026-10-10; DL-547, DL-586, DL-581, DL-587) — duplication with no regressions: fingerprint capture; a `/// REUSE:` marker on the canonical item (your docstring-keyword idea) backed by clippy bans and a copy count that only goes down; how heavy, (a)(b)(c); order R1-R3; cargo-mutants and StrykerJS; D1-D5. Its D1 asks how DL-548's 60 s is enforced when DL-547 never gates time.
  - **f0aead58** (closed 2026-10-10; DL-579) — Rust copied across 4 hosts. D1 wire `evict_inventory`; D2 remove the compiled fallback fence; D3 retries use `storage.write.max_attempts`; D4 remove the codex/omp adapters until after MVP; D5 one PDF ingest pipeline everywhere. Eviction (D1) and desktop PDF (D5) are settled; their work is owed.
  - **ce93e88d** (team 4) — front-end cleanup: 3 trust prompts vs 1 ruled; the error text copied 59 times; 5 paste paths; 58 of 61 desktop-calling files with no timeout; knip not gated; D1-D4. See [Q3](#q3).
  - **07721811** (closed 2026-10-10; DL-566, DL-581, DL-587) — fakes: 84 front-end test files and about 15-22 Rust test doubles fake Hylla's own code, and about 56 real-thing tests never run. Rec: one front-end-only test lane (amends DL-436 item 1), real-thing tests nightly, a lint guard on the fake count. See [Q5](#q5).
  - **45b419fb** (team 2) — the "Cascade" graph cluster is `hylla_config::Cascade` (the config resolver), not the retired process; 9 small leftover choices.
- **Words used:**
  - *lane*: one piece of work an agent does on its own branch and build folder.
  - *clean-up*: removing a second copy of code that does the same job.
  - *spaghetti*: your word for duplicated, tangled code.
  - *SKIP*: a test that could not run; it must never count as a pass (DL-435).

<a id="q1"></a>
### Q1 · Look first (board Q35 part A)

- **In short:** What is asked: before building, must a lane look for code that already does the job, and is that checked? **You answered a** (board Q35, A-yes, 2026-10-04).
  - Why: a code review found about 90 places where the same job was built twice (card 062d9b15).
  - Example: three different 'how long to wait when the database is busy' rules, one per database file.
  - Why it happened, in the orchestrator's words: 'nobody required it to look for what already existed. I accepted those lanes.'
  - Ruled: 'Work is not done twice' (DL-425 item 4). Open: how to enforce it.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *lane*: One piece of work an agent does on its own branch and build folder, then hands back.
  - *independent check*: A separate agent that reviews a lane before it lands and can refuse it.
  - *WHY*: A short written reason in the code.
  - *detector*: A future Hylla feature that finds duplicate code by itself, after dogfood.
- **Ruled:** "Work is not done twice" (DL-425 item 4).
- **Options:** **a** a lane that builds a second copy of an existing job is refused by its independent check, unless a written reason (a WHY) says the first copy cannot be extended · **b** the same rule in the agents' instructions (briefs) only, with no check · **c** wait for a detector.
  - *Means (a, Rec, YOUR ANSWER):* The checker refuses a lane that rebuilds an existing job without a written reason.
  - *Costs (a):* Small: one more step in the lane's check.
  - *Opens or blocks (a):* Also governs T9 (reuse the app's protected-folder list) and O4 (formatters set up the same way as language servers). Foundation adds cheap tests that each job exists once: one way to upgrade a database file, one clock, one id maker.
  - *Means (b):* Agents are told; nothing checks.
  - *Costs (b):* None.
  - *Opens or blocks (b):* Repeats a known failure: 'knowing the rule doesn't enforce it'.
  - *Means (c):* Rely on Hylla finding duplicates later.
  - *Costs (c):* None now.
  - *Opens or blocks (c):* Duplicates keep landing until after dogfood.
- **Debaters:** All three: a. Foundation adds cheap single-source tests (one migration runner, one clock, one UUID mint).
- **Rec: a.** Before building, a lane looks for code that already does the job. Its independent check refuses a second copy unless a written reason says the first cannot be extended. A rule only in instructions is not enough: "knowing the rule doesn't enforce it". All three reviewers agree.
  - *Why:* A rule only in briefs has already failed; the lanes that built the 90 duplicates had the rule in spirit. All three debaters chose a.
- **Your answer so far:** You chose a, on board card Q35 (`062d9b15`): "A-yes" (2026-10-04). Same as the Rec.
- **Missing to decide:** Nothing left to decide. Still to design: what the check looks for. Card c305a1be proposes it: a `/// REUSE:` marker, clippy bans and an xtask copy count that only goes down (5 decisions).
- **Card:** `062d9b15`, c305a1be.
- **Unblocks:** Wave 1: every lane's check that refuses a second copy of code that already exists.
- **Shapes:** [Q2](#q2), [T8](#t8), [T9](#t9), [O4](#o4)

<a id="q2"></a>
### Q2 · Which clean-ups go first (board Q35 part B)

- **In short:** What is asked: which duplicate code is cleaned up BEFORE the board-and-projects build: four big lanes, only what that build would copy, or none? **You answered b** (board Q35, B-narrow, 2026-10-04).
  - You ruled that build happens in one go (DL-438 item 6). It is NOT a git push.
  - Why: that build adds tables, database files, embeddings and commands, and today each has two or three ways to be built.
  - Example: a new 'projects' table would have to pick one of three ways to upgrade a database file.
  - Known bug: the UUID-making SQL is patched by text replacement at three call sites.
  - Already exists: a shared database layer, crate hylla-sqlite, that settings, corpus and audit open through.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *the build / the push*: the one board-and-projects build (DL-438 item 6). Not a git push.
  - *crate*: One Rust package in Hylla's code, like hylla-sqlite.
  - *seam*: one shared piece of code every caller goes through, here crate hylla-sqlite.
  - *one shared function per new board command*: each new board action is written once and called by the app, the dev server and MCP alike, instead of a copy per surface.
  - *lock policy*: What to do when a database file is busy: wait how long, then fail how. Three different ones today.
  - *migration ladder*: Numbered upgrade steps for a database file, plus a stamp saying which step it is on. Changed since: DL-601 item 1.
  - *UUID mint*: The code that makes unique ids for rows.
  - *host opener*: One function that opens settings, code and board databases at startup, used by the CLI, MCP, dev server and app.
  - *embedding runtime*: The code that calls the embedding model, with its time limit and size guard. Board items will need it once they are embedded.
  - *fail-loud clock*: The 'time now' helper. It is written eight times; five copies write 0 on a bad clock instead of failing. Mention receipts will record times with it.
  - *settings.db*: Hylla's one settings database, the one runtime truth for settings (DL-465 item 1).
- **Code:**
  - A stock-SQLite connection seam already exists: crate `hylla-sqlite` (`Conn`), "Every Hylla database opens through it" ([lib.rs](crates/hylla-sqlite/src/lib.rs)); hylla-settings, hylla-storage-sqlite and hylla-audit use it.
  - Still split: three lock policies (`WriteContention`, `OpenLockBudget`, audit's compiled `BUSY_TIMEOUT` of 30 s), separate migrators, and the UUID mint.
  - `UUID_V4_SQL` still has `abs(random()) % 4`, patched by `.replace` at three sites ([migrate.rs](crates/hylla-settings/src/migrate.rs)).
- **Options:** **a** four focused Rust lanes first · **b** only what the board build would copy · **c** none first.
  - *Means (a):* The database layer; app startup and ingest setup; desktop commands sharing the dev server's code; one config system (settings.db only).
  - *Costs (a):* Large in total; each lane medium.
  - *Opens or blocks (a):* Cleanest base, but holds up the board build longer.
  - *Means (b, Rec, YOUR ANSWER):* Extend hylla-sqlite to one lock rule, one migration ladder per file, one UUID maker fixed at source. Also one host opener, one embedding runtime, one fail-loud clock, one shared function per new board command. Everything else is cleaned by the lane that touches it.
  - *Costs (b):* About 3 Rust lanes, run two at a time (estimate). Seam ~2,270 lines in play, opener ~410, embedding ~310, clock ~50.
  - *Opens or blocks (b):* The embedding runtime is the base for B14 (what happens when embedding a board item fails). The config clean-up rides in the projects lane as far as it touches.
  - *Means (c):* Every clean-up happens inside feature lanes.
  - *Costs (c):* None up front.
  - *Opens or blocks (c):* The board build adds a third or fourth copy of each.
- **Debaters:** All three: b.
- **Rec: b.** First clean up only what the board build would otherwise copy once more. Everything else is cleaned by the lane that touches it. All three reviewers agree.
  - *Why:* The build is to be 'done once and done right' (DL-438 item 6), and no clean-up wave may block feature work (DL-436). b cleans only what the build stands on. All three debaters chose b.
  - extend the shared database layer that already exists (crate `hylla-sqlite`): one rule for a busy database file (lock policy), one numbered list of upgrade steps with a version stamp per file (migration ladder), one id maker fixed where it is made (UUID mint);
  - one function that opens the databases at startup (host opener); one embedding caller (embedding runtime); one clock that fails loudly on a bad time; one shared function per new board command.
  - The rest rides in the lane that touches it (DL-436 item 1).
  - Changed since: DL-601 item 1 (before release each migration is proven on a copy, run once, then deleted; an older file is refused naming its version).
- **Your answer so far:** You chose b, on board card Q35 (`062d9b15`): "B-narrow" (2026-10-04). Same as the Rec.
- **Missing to decide:** Nothing left to decide. All sizes are still estimates. The order is refined on cards f0aead58 (Rust, D1-D5) and c305a1be (R1-R3).
- **Card:** `062d9b15`.
- **Unblocks:** Wave 1, Rust lane A: the clean-ups before the board build (one lock rule, one upgrade ladder, one id maker).
- **Depends on:** [I2](#i2) — agent ids are UUIDv7 (DL-535 item 1); the one UUID maker must mint v7, and today's UUID_V4_SQL mints v4.
- **Shapes:** [B14](#b14), [F4](#f4)

<a id="q3"></a>
### Q3 · Front-end prerequisites

- **In short:** What is asked: do six front-end clean-ups run as their own lanes, or as the first steps of the board lane?
  - The six: one navigation store; one polling helper; one error and refusal helper; a graph that updates in place instead of rebuilding; board and graph tests on the app's real screen, not a separate test page; one trust prompt.
  - Why: otherwise new board screens add a fifth way back, more pollers, and 'Open as project' on top of today's two trust prompts.
  - The orchestrator may rule this one itself (DL-337 item 10).
  - **CLI trust and Valv:** the developer chose interactive CLI trust (A) on `q-trust-cli-and-old-file-answers-2026-10-24`. This does not settle the future authorization mechanism. Discuss it with them in [K1](#k1): "a kind of valv sudo type thing" to trust directories, repositories or files, but "it doesn’t add that to the terminal env the way sudo does." Their candidates are a rotating copy/paste passkey, temporary or persistent access for a specific agent, or an authorized workflow for a large batch of trusted corpora. These are discussion candidates, not permission for agents to grant themselves trust. Decide prerelease placement with them; do not infer a deferral.
- **Words used:**
  - *front-end-only lane*: A lane that changes no Rust; up to three may run beside two Rust lanes (DL-431).
  - *poller*: Code that asks 'anything new?' on a timer; there are five or more hand-written ones.
  - *'no Rust changed' check*: A tool that fails a front-end lane if it touched Rust files (card f462ad49); front-end-only detection is built; whether it refuses a lane that changed Rust: not checked.
- **Options:** **a** their own front-end lanes · **b** inside the board lane.
  - *Means (a, Rec):* Each runs beside the Rust clean-ups.
  - *Costs (a):* Needs the 'no Rust changed' check built first.
  - *Opens or blocks (a):* They touch navigation, graph and settings, which other lanes use too, so landing them early helps everyone.
  - *Means (b):* They become the board lane's first steps.
  - *Costs (b):* No new tooling.
  - *Opens or blocks (b):* The board lane grows and starts later.
- **Rec: a.** The six front-end clean-ups run as their own lanes: one Back history (nav store), one helper that asks 'anything new?' on a timer (poller), one helper for errors and refusals, a graph that updates in place, board and graph tests on the real app screen, one trust prompt. First build the check that fails a front-end lane if it changed Rust (card `f462ad49`). The orchestrator can rule this (DL-337 item 10).
  - *Why:* These areas are shared by many lanes, so fixing them once, early, avoids each lane working around them.
- **Update, card ce93e88d (research team 4):**
  - Already fixed: the card opens in the board; one PDF viewer; one board reader (the card's list; not each re-checked).
  - Still open: 3 trust prompts against the 1 ruled; error text copied 59 times; 5 paste paths; 58 of 61 desktop-calling files with no timeout; knip not gated.
  - The card gives an order and 4 decisions (D1-D4) for you.
- **Card:** ce93e88d.
- **Unblocks:** Wave 1: the six front-end clean-ups, in their own lanes or inside the board lane.
- **Shapes:** [S8](#s8), [P2](#p2)

<a id="q4"></a>
### Q4 · Show the spaghetti on the board

- **In short:** What is asked: import the duplicate-code review's findings as board cards linked to the files, once cards can link to files?
  - Show the duplicated ('spaghetti') code on the board as cards?
  - Each finding from the duplicate-code review becomes a 'finding' card linked to the files of both copies.
  - Example: a card 'three lock policies' linked to the three files; the lane that touches those files sees it on its plan.
  - This is the code review, NOT the audit log.
  - Counts disagree: the card says about 90 findings; the findings file holds 183 entries over 16 passes; the count after removing repeats is not proven.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *plans link*: A board link from a card to files it is about (B6).
  - *finding card kind*: A declared card type for review findings (B7).
  - *benchmark*: Known right and wrong answers to test a future duplicate detector against.
- **Options:** **a** import now, once cards can link to files · **b** wait for the detector.
  - *Means (a, Rec):* The board gets its first map of the mess, and the findings become the test set for the later detector.
  - *Costs (a):* Small.
  - *Opens or blocks (a):* Needs file links on cards (B4/B6) and a 'finding' kind (B7). Planned for Wave 5.
  - *Means (b):* Findings stay in the review file until Hylla finds duplicates itself.
  - *Costs (b):* None now.
  - *Opens or blocks (b):* Nothing on the board until after dogfood.
- **Rec: a.** Import the code review's findings ([findings.md](.hylla/evidence/2026-10-02-second-implementation-audit/findings.md): 183 entries over 16 passes; the count after removing repeats is not proven) as cards of kind 'finding', each linked to the files of both copies (a **plans** link, [B6](#b6)), once cards can link to files. They are the test set for a later duplicate finder, after dogfood. All three reviewers agree.
  - *Why:* It makes the duplicates visible to each lane now, and gives a ready-made test set for the detector later. All three debaters agreed.
- This is the second-implementation code review, not the audit log.
- **Missing to decide:** Cards cannot link to files yet. The de-duplicated count is not proven.
- **Card:** `062d9b15`.
- **Unblocks:** Wave 5: the code review's findings, imported as cards.
- **Shapes:** none

<a id="q5"></a>
### Q5 · Rust skips

- **In short:** What is asked: for Rust tests that print SKIP and then count as passed: install what they need and fail if it is missing (a), or move them to a separate run (b)?
  - 8 Rust tests print 'SKIP' and stop, so they probably count as PASSED.
  - Ruled: a test that cannot run reports SKIP, never PASS (DL-435 item 3).
  - Example: a PDF test needs pdfium (the PDF library). With pdfium missing, it prints SKIP and the run turns green.
  - If left alone: green runs that tested nothing.
  - Already approved (card 5ff97333): pdfium is downloaded, pinned and hash-checked for CI and lanes; a missing tool shows one 'NOT COVERED' mark, never a plain pass. That card counts 12 tests that silently pass. The 8 here is a separate count (places that print 'SKIP' or 'skipping' in hylla-doc, hylla-cli and app/src-tauri). The two counts are not reconciled.
  - The orchestrator may rule this one.
- **Words used:**
  - *provision*: install what a test needs before it runs.
  - *gate*: the full test run that must pass before a push.
  - *honest skips*: tooling ruled to go ahead of all lanes (DL-436 item 1), so a skipped test is shown as skipped.
  - *#[ignore]*: a Rust tag that leaves a test out of normal runs.
- **Code:** 8 sites print SKIP and return ([whole-code-quality](.hylla/evidence/2026-10-02-planning/whole-code-quality.md) §2.9).
- **Options:** **a** install what each test needs; missing = FAIL · **b** move them out of normal runs into a separate run.
- **Rec: a.** Install what a test needs so it runs; where it is still missing in a gate, the test FAILS (matches the pdfium ruling, card `5ff97333`). Orchestrator can rule.
  - *Means (a, Rec):* Install what tests need; missing = FAIL. pdfium, language servers and the like are installed in CI and lanes; a missing one turns the run red.
  - *Costs (a):* Medium, built with the honest-skips tooling.
  - *Opens or blocks (a):* Matches your pdfium ruling.
  - *Means (b):* Move them out of normal runs: tag them #[ignore] with a reason, and add a separate run of ignored tests.
  - *Costs (b):* Small to medium.
  - *Opens or blocks (b):* One more run to keep alive; there are already 48 #[ignore] lines, and whether a gate runs them is not checked.
  - *Why:* It matches what you approved for pdfium, and a missing tool shows red, not green.
- **Missing to decide:** not proven per site that each of the 8 reports PASS. Whether Rust's runner or nextest can report a run-time SKIP is not checked with Context7.
- **Card:** `5ff97333`.
- **Unblocks:** Tooling, outside the waves: honest Rust test skips; a missing tool fails the run instead of passing it.
- **Depends on:** DL-581 item 1 — real-thing tests run nightly ([D1](#d1)); that is close to option b.
- **Shapes:** none

---

<a id="sec-d"></a>
## D · Dependencies and tooling

- **In short:** What is asked: context: dependencies and tooling: three waiting board questions (D1-D3).
  - Three waiting board questions about tooling, each on its own. NOT a choice.
  - D1 (board Q28): the daily 07:00 watch. **Ruled: a scheduled GitHub workflow** (card 924816fc), not a Mac job.
  - D2 (board Q10 b): **answered a** (DL-534 item 9).
  - D3 (board Q21): **answered**, rules 2-6 adopted (DL-535 item 5).
  - **Rust tool versions (card a811531b):** one shared source of every Rust tool version, from rustup and the repo's pins only, never Homebrew (DL-544 item 1). rust-analyzer and rust-src are in `rust-toolchain.toml`.
    - The card is cut down to one open item: exclude nextest, llvm-cov and deny from your daily `cargo install-update -a`, so they move only with a repo bump. **Needs you.**
  - **Ruled since:** DL-593 items 2 and 4 (latest stable under the 72-hour rule; MIT or Apache-2.0 leaning, credits kept current); DL-594 (MPL and EPL permitted, never modified); DL-587 item 1 (cargo-mutants and StrykerJS approved for a trial).
- **Words used:**
  - *dependency*: an outside library Hylla uses.
  - *72-hour wait*: new versions wait 72 hours before we take them, except named security fixes (HYLLA §2).
  - *bage*: our own parser library (we own it; fixes go there, DL-307).
  - *doc comment*: the comment written just above a function.

<a id="d1"></a>
### D1 · The daily watch as a Mac background job (board Q28)

- **Ruled 2026-10-05 on card 924816fc (no DL number yet).** You answered A to "GitHub can run it". This replaces this box's Rec A (the launchd job); the card says "Replaces PLANNING.md D1 option A".
  - A scheduled GitHub workflow runs at 07:00, your time zone.
  - It compares Claude Code's channel docs with the saved copy (DL-439 item 4) and checks last night's CI and security runs.
  - If anything changed or went red: it opens a GitHub issue and sends a phone push. Under DL-549 item 3 every notice goes to APNs and ntfy both.
  - Nothing is installed on the Mac. Actions are pinned exactly (DL-357).
  - The next session turns each open issue into a card. It fits the DL-463 nightly check.
  - Riding on it: real-thing tests nightly (ruled, DL-581 item 1). Not ruled: tool bumps (card a811531b, the orchestrator's restatement, no answer from you).
  - Build slot: card 924816fc "NEXT LANE".
  - The text below is the box as first written, kept for its reasons.
- **In short (as first written):** What is asked: may the daily 07:00 watch be installed as a macOS background job (a file in ~/Library/LaunchAgents) so it survives a restart?
  - What the watch does: reads Claude Code's channel docs and compares them with the copy saved last time (DL-439 item 4); checks last night's CI and security runs. If something changed or went red, it posts a card and alerts your phone. It changes nothing else.
  - Today: it lives inside a Claude session, dies when the session ends, and expires after 7 days.
  - You said it must survive a restart and run at 7 am (card 7c8ab4b8).
  - What gets installed: one file in ~/Library/LaunchAgents for `io.hylla.dailywatch`, running one script kept in the repo.
  - The script is NOT written yet (nothing in the repo mentions dailywatch, 2026-10-03).
  - Separate: the nightly version check (DL-463: keeps every dependency current) is a GitHub workflow, not this job (card e2f5829d).
- **Words used:**
  - *launchd job*: macOS's built-in way to run a script on a schedule; it survives restarts.
  - *channel docs*: Claude Code's documentation on channels, which Hylla's addressed agent messages rely on.
  - *baseline*: the copy of those docs saved last time, to spot changes.
- **Ruled:** a daily read of channel docs (DL-439 item 4). A nightly check bumps what is due (DL-463 item 2); you answered "A" and "I have gh pro", and its build card says "A scheduled GitHub workflow (nightly)" with a `cargo xtask ci-job freshness` entry point (card `e2f5829d`).
- **Options:**
  - **A** a Mac background job that survives a restart (a launchd job named `io.hylla.dailywatch`), running one repo script at 07:00: reads Claude Code's channel docs against the copy saved last time, checks last night's CI and security runs, posts a card and alerts your phone if something changed.
    - *Means:* Runs at 07:00 every day, even after a restart; you can read the script in the repo.
    - *Costs:* Small.
    - *Opens or blocks:* A change to your Mac outside the repo. On macOS such a job is normally removed by unloading it and deleting its one file (general macOS practice, not from a Hylla source).
  - **B** keep the session schedule and re-create it each session.
    - *Means:* Re-created each time a session starts; nothing installed.
    - *Costs:* None.
    - *Opens or blocks:* Misses days when no session runs, which fails your 'survive a restart'.
- **Rec: A.** A Mac background job that survives a restart (launchd), for the 07:00 watch only. The nightly version check (DL-463) is a GitHub workflow, not this job. It adds a file to your Mac outside the repo, so it needs your yes.
  - *Why:* Only A meets your words: it survives a restart and runs at 7 am.
- **Missing to decide:** where its log goes; the exact off command; the script itself.
- **Card:** `7c8ab4b8` (watch), `e2f5829d` (nightly check), 924816fc (the ruling and the build).
- **On the board:** card 373fff9b item 11 asked this (was card 7c8ab4b8, now closed). Answered on card 924816fc: a GitHub workflow.
- **Unblocks:** the daily 07:00 check as a scheduled GitHub workflow (card 924816fc).
- **Note:** after valv ships, an APNs or ntfy credential kept as a GitHub secret would be a second copy of a held key (DL-624); until then DL-624 item 8 keeps today's setup.
- **Shapes:** [B18](#b18)

<a id="d2"></a>
### D2 · A security patch in a dependency (board Q10 b)

- **In short:** What is asked: when a dependency ships a named security fix, take it at once and tell you after, or wait for your OK?
  - Ruled: only a named security patch may skip the 72-hour wait for new versions (HYLLA §2).
  - The only open part: are you told after, or asked before?
  - Example: a crate Hylla uses ships a fix for a known hole. Rec: it goes in, your phone gets a notice.
- **Words used:**
  - *72-hour wait*: Hylla takes a new version only once it is stable and older than 72 hours.
  - *named security patch*: A release fixing a named security hole.
- **Ruled:** "only a named security patch skips the wait" (HYLLA §2).
- **Options:** **a** take it now, phone notice after · **b** wait for your OK.
  - *Means (a, Rec):* The fix lands at once; you are told.
  - *Costs (a):* Small.
  - *Opens or blocks (a):* You can still revert.
  - *Means (b):* Nothing moves until you say yes.
  - *Costs (b):* Small.
  - *Opens or blocks (b):* A known hole stays open until you answer.
- **Rec: a.** Take it now, with a notice to your phone; you can still revert. All three planning agents agree.
  - *Why:* A security hole should close fast, and you can still undo it (card 638fd7cd b).
- **Missing to decide:** Not defined: what counts as 'named', and how you revert.
- **Card:** `638fd7cd` b.
- **Answered a (DL-534 item 9)**, card 373fff9b item 7: a named security fix is taken at once, and your phone is told.
- **Unblocks:** No build wave: the rule for taking a security fix in a dependency (at once, or after your OK).
- **Shapes:** none

<a id="d3"></a>
### D3 · Which unit owns a doc comment (board Q21)

- **In short:** What is asked: accept six rules for which code unit owns a doc comment (fixed in bage, then one full re-ingest), or name the ones you reject?
  - Which piece of code owns the comment written right above it?
  - Ruled: a block's own doc comment belongs to that block, fixed in the parser (DL-423 item 4). A summary scores the unit's own doc comment (DL-421).
  - Today: in Rust, Go, TypeScript and JavaScript the comment above a function belongs to NO unit; it is loose file text. A Python @decorator makes TWO units with the same name for one function.
  - The six rules (Rec: yes to all):
    1. A unit owns the comment directly above it, and its attributes (Rust `#[derive]`) or decorators (Python `@cache`). Today `#[derive]` is its own separate unit.
    2. A decorated Python function is ONE unit, of kind function.
    3. `export` and `export default` belong to the unit they export.
    4. A comment at the end of a line (`x = 1  # note`) belongs to that line's code, never to the next line.
    5. In Go, each type or constant inside a group `type ( A ...; B ... )` is its own unit. Today the whole group is one unit named after the first.
    6. A TypeScript enum member and an interface property are units, as a Rust field and enum variant already are.
  - Unchanged: a comment after a blank line stays loose file text; a module or package doc stays with the file.
  - This blocks only the doc-comment part of summaries; the rest of bage does not wait.
- **Words used:**
  - *unit*: one piece of code Hylla stores and summarises: a function, method, field.
  - *bage*: our own parser library; we fix it there (DL-307). Hylla pins a release tag (Cargo.toml).
  - *re-ingest*: reading all code into Hylla again after the parser changes.
  - *hash*: a unit's fingerprint; it changes because units now start at their comment.
  - *F7 probe*: a check whether code ids stay the same after a re-parse, so card links to code do not break.
- **Ruled:** "A block's own doc comment belongs to that block … fixed at the parser" (DL-423 item 4).
- **Code:** `bage` pinned to a release tag (`Cargo.toml`). We own bage (DL-307).
- **Options:**
  - **a** Yes to all six rules.
    - *Means:* Fix it in bage, release bage, move Hylla to that release, re-ingest once. Re-run the F7 probe in the same lane.
    - *Costs:* Medium in bage (95 tests for these rules are already written and waiting) plus one full re-ingest.
    - *Opens or blocks:* Every documented unit gets a new hash, so card links to code could break unless F7 shows ids hold. Ties to F4 (whether summaries survive the re-ingest).
  - **b** Name the rules you reject.
    - *Means:* Say which of the six you do not want; the rest go ahead.
    - *Costs:* As a.
    - *Opens or blocks:* A rejected rule leaves that comment owned by no unit.
- **Rec: a.** Yes to all six rules. Fix them in bage, release it, move Hylla to that release, and read all code in again once (re-ingest). In the same lane, re-run the check that code ids survive a re-read ([F7](#f7) probe). All three reviewers agree.
  - *Why:* The six rules are the detail of what you already ruled in DL-423 item 4.
- **Missing to decide:** Whether your current summaries survive the re-ingest is not proven (F4).
- **Card:** `9e62a1a8`.
- **Answered (DL-535 item 5)**, card 373fff9b item 10: rules 2-6 adopted as recommended; rule 1 was already ruled (DL-423).
- **Unblocks:** After dogfood: the doc-comment fix in bage, then one full re-read of all code.
- **Shapes:** [F4](#f4), [F7](#f7)

---

<a id="sec-v"></a>
## V · Visual style (DL-425)

- **In short:** What is asked: context: visual style; shapes, text sizes and colours come from one set of CSS variables (V1-V3; V4 is a ruled layout rule).
  - How the app looks: roundness, text sizes, status colours. NOT a choice.
  - Ruled: every shape, size and colour comes from one set of CSS variables, and settings change those variables, so a setting changes every screen at once (DL-425 items 1-2).
  - V1 (board Q15): how round buttons are. V2 (board Q16): text sizes. V3 (board Q17): status colours. V4: which sidebar folds first in a narrow window (ruled, DL-625 item 3).
  - V3 already has your comment: user values from settings win. V1's corner size: confirm 0.625rem in the walkthrough.
  - Ruled since: no pill shapes (DL-545); sizes, spacing, type and corners in rem/em, with a check that counts hard pixels and only goes down (DL-550).
  - Ruled since: DL-606 (every panel keeps the size you gave it); DL-615 (every layout choice is kept; sidebars open at their minimum, a default only where you set nothing).
  - Read in any order; V1 is the smallest.
- **Words used:**
  - *CSS variable / style variable*: one named value every control reads, so changing it changes all of them.
  - *theme*: a set of colours you choose that every screen reads (default Catppuccin Mocha).

<a id="v1"></a>
### V1 · How round controls are (board Q15)

- **In short:** What is asked: make button roundness one variable now (you pick 6/8/10/12px from screenshots) and a setting right after?
  - How round buttons and controls are.
  - Built: buttons read the one `--radius` variable (0.625rem); the pills that came from terax are gone.
  - You said the new phone buttons are 'way too round' (card 967d4f80).
  - Ruled: every shape comes from one set of CSS variables, and settings change those variables (DL-425 items 1-2).
- **Words used:**
  - *CSS variable*: One named value (like 'control corner radius') that every control reads, so changing it changes all of them.
  - *corner radius*: How round a corner is, in pixels.
- **Code:** `--radius` = 0.625rem ([globals.css](app/src/styles/globals.css)); [button.tsx](app/src/components/ui/button.tsx) no longer uses `rounded-4xl`.
- **Options:** **a** a variable now, then a setting right after · **b** keep the pills (fully round buttons) · **c** a variable only, no setting.
  - *Means (a, Rec):* One 'control corner radius' variable for buttons, inputs, selects, toggles and badges, set to today's value so nothing moves. You then see screenshots at 6, 8, 10 and 12px and pick. Then a 'Corner radius' setting.
  - *Costs (a):* Small; the setting is a few lines once the variable exists.
  - *Opens or blocks (a):* Meets DL-425; applets build on the same variables (DL-425 item 3).
  - *Means (b):* Pills stay; only buttons touching their container's edge are fixed.
  - *Costs (b):* Small.
  - *Opens or blocks (b):* Leaves the look you called too round.
  - *Means (c):* The variable, no setting.
  - *Costs (c):* Small.
  - *Opens or blocks (c):* Users cannot change roundness.
- **Rec: a.** A roundness variable now, with screenshots at 6, 8, 10, 12px for you to pick from; a setting right after. All three planning agents agree.
  - *Why:* The variable is small and lets settings change shape; the setting is nearly free after it.
- **Ruled since:**
  - **Option b is closed** (DL-545): no pill shapes anywhere, for any control, badge, chip, button or menu item. The one exception is a small single-line search input. One corner variable, picked from real-app screenshots on desktop AND phone.
  - **Clarified (DL-551, 2026-10-06):** no pills means MODERATE corners, not square ones. Shapes round by nature stay round: the search input, switches (rounded track, round knob), dots, avatars, count badges, round icon buttons. Corners come from the one variable through the standard steps, with no per-box capping. A lane that made switches square and boxes nearly square read the rule too far; that look is rejected.
  - **rem, not px** (DL-550): sizes, spacing, type, corners and gaps use rem/em; the corner variable is in rem. A check counts hard-pixel sizes, and the count only goes down. Judging shots are clean close-up crops, with a plain label above each (e.g. "4 px / 0.25rem").
- Ruled: no pills (DL-545, DL-551); one --radius moves every corner. Corner size: confirm 0.625rem in the walkthrough.
- **Card:** `967d4f80`, c037e2ce.
- **On the board:** card 373fff9b item 1 asked this (was card 967d4f80, now closed). Still open: the size, after the clean shots.
- **Unblocks:** Wave 1, front-end lane 3: one roundness variable in rem for every control, no pills (and a setting).
- **Shapes:** none

<a id="v2"></a>
### V2 · Text sizes (board Q16)

- **In short:** What is asked: name every text size as a variable, then cut to about six sizes area by area with screenshots?
  - Text sizes in the app.
  - Today about 590 places set a text size by hand, with about 16 different values; some are half a pixel apart (10.5, 11, 11.5 px). The card said 586 and 13.
  - Ruled: size comes from one set of variables (DL-425 item 1).
  - Example: a small label in Settings is 11px in one place and 10.5px in another, for no reason.
- **Words used:**
  - *NAME*: Give each size a named variable; nothing changes on screen; a test forbids hand sizes.
  - *CUT*: Reduce to about six sizes (for example tiny, small, body, large, title, heading).
- **Options:** **a** both: name first, then cut one area at a time with screenshots · **b** name only · **c** cut only.
  - *Means (a, Rec):* Safe step first, then you review each area.
  - *Costs (a):* Name: small to medium. Cut: medium.
  - *Opens or blocks (a):* Stops new mess at once; applets get a scale to build on.
  - *Means (b):* Every size named; screens unchanged.
  - *Costs (b):* Small to medium.
  - *Opens or blocks (b):* Keeps 16 near-identical sizes.
  - *Means (c):* Straight to about six sizes.
  - *Costs (c):* Medium.
  - *Opens or blocks (c):* Screens change at once, without the safety step.
- **Rec: a.** Both: name the sizes as variables, with a test forbidding hand-set sizes; then cut to about six, with screenshots per area. All three planning agents agree.
  - *Why:* Naming is safe and stops new hand-written sizes today; cutting changes what you see, so it needs your eyes.
- **Ruled since:**
  - one base, default 12 (DL-589, DL-592);
  - the DL-598 item 1 ratios as starting steps;
  - each component takes its own steps (DL-609 item 1, which relaxes DL-598 item 2);
  - its own base in its own settings (DL-599, DL-608 item 1);
  - the bold step is a General setting (DL-609 item 2).
- **Missing to decide:** the shipped bold default, chosen from pictures.
- **Card:** `5afd7d75`.
- **Answered a (DL-534 item 5)**, card 373fff9b item 2: name the sizes now, then cut one area at a time with screenshots.
- **Ruled since (DL-550 items 1-2):** sizes, spacing and type use rem/em, never hard pixels (except a hairline or a device-pixel canvas). A check counts hard-pixel sizes, and the count only goes down.
- **Unblocks:** Wave 1, front-end lane 3: named text sizes in rem, then fewer of them.
- **Shapes:** none

<a id="v3"></a>
### V3 · Status colours (board Q17)

- **In short:** What is asked: make status colours theme variables with a contrast test, and close the card?
  - Status colours (success, warning, private, live) as theme variables.
  - Today they are fixed colours (amber for warning, green for live), so a custom theme cannot change them.
  - You already said: 'ALL colors are vars. They NEED to be theme based ALWAYS' (card b6cb1f15).
  - What is left: only the variable names, and how your own settings values plug in.
- **Words used:**
  - *theme*: A set of colours the app ships (and you can choose) that every surface reads.
  - *contrast test*: A check that text stays readable on its background in every theme.
- **Ruled in substance:** "ALL colors are vars. They NEED to be theme based ALWAYS" (your words, card `b6cb1f15`).
- **Options:** **a** variables with defaults and a contrast test; close the card · **b** required: every theme must define each status colour · **c** leave the fixed colours.
  - *Means (a, Rec):* 3-4 status variables (success, warning, info, plus their text colours) with defaults; themes may set them; existing themes keep working.
  - *Costs (a):* Small to medium, about 60-105 places.
  - *Opens or blocks (a):* Matches your words.
  - *Means (b):* Same, but every theme must define each status colour.
  - *Costs (b):* Same plus theme updates.
  - *Opens or blocks (b):* Stricter; a theme missing one fails.
  - *Means (c):* Keep fixed colours.
  - *Costs (c):* None.
  - *Opens or blocks (c):* Goes against your words.
- **Rec: a.** Status colours become theme variables, with defaults and a contrast test; only the names remain. Close the card.
  - *Why:* It is what you already said.
- **Your answer so far:** Your comment here (2026-10-03 00:59): 'ok, but all things based on the themes we offer and all css in vars, and we use the vars the user defines in their settings!' That matches the Rec and adds one thing the Rec did not spell out: a user's own values from settings win.
- **Missing to decide:** Variable names not proposed. Count of places not proven (59 counted vs the card's 105).
- **Also binding (DL-550):** any size these colours sit on (badges, borders, gaps) uses rem/em; judging shots are clean and labelled.
- **Ruled since:** DL-604 (the bell's badge uses the theme accent); DL-610 item 5 (a count badge's accent is nudged per theme just enough for contrast); DL-612 (the phone nav dot uses the theme's own accent, no fixed red).
- **Card:** `b6cb1f15`.
- **Unblocks:** Wave 1, front-end lane 3: status colours as theme variables.
- **Shapes:** [S7](#s7)

> **Evan, 2026-10-03 00:59:** ok, but all things based on the themes we offer and all css in vars, and we use the vars the user defines in their settings!

<a id="v4"></a>
### V4 · A narrow window: the right sidebar folds first

- **In short:** What is asked: nothing; it is ruled (DL-625 item 3).
  - When the window is too narrow for both sidebars, the right sidebar folds first.
  - The left sidebar is navigation, so it stays open longest.
  - Example: you drag the Mac window narrower. The right sidebar folds. The left one stays until there is no room for it either.
  - This works with DL-606 and DL-615: a fold never changes the width you set. When room comes back, the sidebar opens at your width again.
  - Not checked here: what today's app does on a narrow window.
- **Words used:**
  - *left sidebar*: the navigation sidebar.
  - *right sidebar*: the panel on the right side of the window (for example the board).
  - *fold*: the sidebar closes because there is no room; it is not your choice to close it.
- **Ruled:**
  - When the window is too narrow for both sidebars, the right sidebar folds first; the left is navigation (DL-625 item 3, card 0ed8797b "A").
  - Broken if: the left sidebar folds before the right (DL-625).
  - Every panel keeps the size you gave it; a size that cannot fit is drawn smaller for now and comes back when room comes back (DL-606 items 1-2).
  - Every layout choice is kept; sidebars open at their minimum width (DL-615).
- **Card:** 0ed8797b ("A" = all recommendations).
- **Unblocks:** the narrow-window rule for both sidebars, on Mac and iPad.
- **Shapes:** none

---

<a id="sec-o"></a>
## O · Other waiting cards

- **In short:** What is asked: context: other waiting board cards that fit no other section (O1-O6).
  - Old questions from the board that are still waiting. Each one stands alone. NOT a choice.
  - O1 (board Q8 cont.): giving summaries the docs of outside libraries, six small questions.
  - O2 (board Q29): three vision ideas: MVP, after, or drop. It needs U3 answered first.
  - O3 (board Q10 a): are two research demos still needed before release?
  - O4 (board Q33): how the editor picks a code formatter.
  - O5 (board Q14): close a question this planning file already answers.
  - O6: leftovers from the Tillsyn comparison; only C6 is open. C7 is overtaken (DL-549, DL-588 item 2); the memory files were deleted (DL-535 item 7).
  - **Since 2026-10-05:** O1, O3 and O4 are answered (DL-534 item 8, DL-535 items 2 and 4); O2 is settled in the walkthrough (DL-535 item 8); in O6 the delete is done and C7 is overtaken (DL-535 item 7, DL-549). Only O6's C6 is open.
- **Words used:**
  - *board Qn*: a question card on today's board, e.g. board Q14.
  - *Tillsyn*: your earlier board project, used as lessons (DL-209).

<a id="o1"></a>
### O1 · Dependency docs in summaries (board Q8 cont.)

- **In short:** What is asked: six yes/no/later questions about giving a summary the docs of the outside libraries a unit uses.
  - The cards: 'all' accepts all six Recs. Each other card is the other answer to one question, named by its number, e.g. '1-yes' = question 1, yes.
  - The six questions (Rec in brackets):
    1. Cheap-model pass at MVP? [NO]. Other: yes for oversized docs only, or yes for all. Costs model time again on every change above that unit; your idea, built before measuring.
    2. Hold raw doc text between ingest and summary, outside the graph? [ONLY IF E1 FAILS]. YES costs little, but changes DL-423 (outside docs not stored). It sits beside DL-466 item 1 (every store but settings is a graph); how that ruling bears on it is not proven.
    3. Run E1-E3 before ruling on kept summaries? [YES]. NO: no cost now; a wrong choice spreads upward.
    4. A declared skip list per language? [LATER, after E3]. NOW: possible; not sized.
    5. Let the summary agent ask for full docs through a tool? [LATER]. NOW: possible; not sized.
    6. Capture types, traits, macros and constants a unit uses, not only calls? [YES]. LATER: saves bage work, but a summary misses most of what a unit uses.
  - Already ruled: a summary gets the docs of the libraries that unit uses, in the prompt, never stored on a node (DL-421 item 1, DL-423 items 1-2).
  - Already ruled: docs bigger than a size you declare are trimmed, and every drop is reported (DL-443 item 2).
  - Your idea, still open (DL-443): a cheap model condenses big docs first, and those condensed summaries are kept and reused.
  - Today a summary gets no outside docs: only the unit's code, its children's summaries and its internal dependencies' summaries.
  - Nobody has measured that outside docs make summaries better.
  - Risk: one wrong kept summary of a library reaches every unit that uses it, and everything above.
  - Example: summarising a bage function that calls serde; should it see serde's docs, and how much?
  - Three measurements on Hylla's own code would settle it:
    - E1: can a library's docs be re-read from its own file at the stored line, without storing anything?
    - E2: how many tokens of outside docs per unit, across the corpus?
    - E3: summarise 50 real functions five ways and score each against a human-checked answer.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *kept summary*: A condensed summary of a library's docs, stored once and reused on later ingests instead of re-reading the docs.
  - *key (version vs hash)*: How a kept summary is looked up. Your idea used the library's version. The agents found a library's doc text changes with feature flags and platform, and the standard library has no lock-file version; a hash (fingerprint) of the doc text itself always matches.
  - *cheap-model pass*: A small, cheap model condenses library docs before the main summary.
  - *skip list*: A declared list per language of what to leave out (for example, standard library: signature only), every skip reported.
  - *capture types, traits, macros, constants*: Record those uses in bage, not only function calls. Today only calls are stored.
- **Options:**
  - **all** Accept all six Recs: 1 no cheap model at MVP · 2 hold raw doc text only if E1 fails · 3 measure first · 4 skip list later · 5 doc-asking tool later · 6 record types and the rest too.
    - *Means:* No cheap model at MVP; hold raw doc text only if E1 fails; measure first; skip list and doc-asking tool later; capture types and the rest now.
    - *Costs:* Medium: three measurements, plus capture work in bage.
    - *Opens or blocks:* Nothing stored outside the graph unless E1 fails. Your idea survives in this form: later, only if a measurement shows trimming loses real content, condensing only oversized pieces, keyed by a hash of the text, outside the graph, off by default.
  - **1-yes** Question 1, yes: a cheap-model pass at MVP, for oversized docs only, or for all docs.
    - *Means:* A cheap model condenses oversized docs (or all docs) at MVP. Say which in the comment field.
    - *Costs:* Model cost again on every change above that unit.
    - *Opens or blocks:* Your original idea, built now rather than after measuring.
  - **2-yes** Question 2, yes: hold raw doc text now.
    - *Means:* Hold raw doc text between ingest and summary, outside the graph, whatever E1 shows.
    - *Costs:* Small.
    - *Opens or blocks:* Changes DL-423 (outside docs are not stored). It sits beside DL-466 item 1 (every store but settings is a graph); how that ruling bears on it is not proven.
  - **3-no** Question 3, no: rule on kept summaries without measuring.
    - *Means:* Decide about kept summaries now, without E1-E3.
    - *Costs:* None now.
    - *Opens or blocks:* A wrong choice spreads to everything above.
  - **4-now** Question 4, now: a declared skip list per language at MVP.
    - *Means:* Build the per-language skip list before E3, not after.
    - *Costs:* Possible; not sized.
    - *Opens or blocks:* Lands before E3, which the Rec waits for.
  - **5-now** Question 5, now: the summary agent may ask for full docs through a tool at MVP.
    - *Means:* Build the doc-asking tool now.
    - *Costs:* Possible; not sized.
    - *Opens or blocks:* Lands before the measurements the Rec waits for.
  - **6-later** Question 6, later: capture only calls for MVP.
    - *Means:* Types, traits, macros and constants are captured after MVP.
    - *Costs:* Saves bage work now.
    - *Opens or blocks:* A summary sees calls but misses most of what a unit uses.
- **Rec: all.** Accept all six: 1 no cheap model at MVP · 2 hold raw doc text only if E1 fails · 3 measure (E1-E3) before deciding on kept summaries · 4 skip list later, after E3 · 5 doc-asking tool later · 6 also record the types, traits, macros and constants a unit uses, not only its calls.
  - *Why:* Measure first: nobody has shown outside docs help, and a wrong kept summary would spread upward. All three debating agents ended there, two having started on your side.
  1. cheap-model pass at MVP: NO
  2. hold raw doc text between ingest and summary, outside the graph: ONLY IF E1 FAILS
  3. run measurements E1-E3 before ruling on kept summaries: YES
  4. a declared skip list per language: LATER, after E3
  5. let the summary agent ask for full docs through a tool: LATER
  6. capture types, traits, macros and constants too: YES
- The ruling nearest to item 2 is DL-466 item 1: every store but settings is a graph. How it bears on item 2 is not proven.
- **Missing to decide:** no sizes for questions 4 and 5 if taken now. New since this box was written: DL-478 (2026-10-04) puts summaries on the direct OpenAI-compatible API route. Its item 3 makes extra tools such as Context7 declarable per route and off by default, which is close to question 5. Its item 4 recommends models stronger than the 'flash' class, with a small model only where a tier shows no loss, which is close to question 1. Whether DL-478 answers questions 1 and 5 is yours to say.
- **Card:** `93ee1544`.
- **Answered (DL-534 item 8)**, card 373fff9b item 5: all six Recs stand. No condensing model at MVP; measure E1-E3 first; raw docs outside the graph only if E1 fails; skip list and full-doc tool later; record types, traits, macros and constants before MVP.
- **Unblocks:** No build wave yet: the three measurements E1-E3, and recording types, traits, macros and constants in bage.
- **Shapes:** none

<a id="o2"></a>
### O2 · Vision ideas with no ruling (board Q29 items 1-3)

- **In short:** What is asked: three vision ideas (agent side panel, run-time workflows, fusion judge): MVP, after, or drop?
  - Three ideas in the vision file have no ruling. For each: MVP, AFTER or DROP.
  - 1 Agent side panel: a chat panel talking to an agent over your own data, even with no project open.
  - 2 An orchestrator that builds a workflow as it runs; saving it for reuse is optional.
  - 3 A fusion judge with a fixed report: where agents agree, conflict, gaps, points only one made, blind spots.
  - Item 4 (an audit agent that splits blame) is in U3: under DL-467 Hylla builds no auditing agent.
- **Words used:**
  - *orchestrator*: The agent that plans and hands out work to other agents.
  - *fusion*: Combining several agents' answers into one.
  - *definition*: A user-editable file Hylla runs, never compiled code (HYLLA §1).
- **Rec: all AFTER.** None of the three ideas is built before MVP. All three reviewers agree.
  - *Means (all AFTER, Rec):* None is built before MVP. Item 3, when it comes, lands as a definition users can edit.
  - *Costs (AFTER):* None now.
  - *Opens or blocks (AFTER):* Item 2 goes to the workflows redesign after mobile.
  - *Means (MVP for one or more):* Build it before release.
  - *Costs (MVP):* Adds MVP work; no size given.
  - *Opens or blocks (MVP):* Delays release.
  - *Means (DROP):* Remove the idea.
  - *Costs (DROP):* None.
  - *Opens or blocks (DROP):* Gone from the vision.
  - *Why:* None is needed to prove the MVP, and item 2 belongs to the workflows redesign you want to do together after mobile.
  1. an agent side panel over your own data;
  2. an orchestrator that composes a workflow at run time;
  3. a fusion judge with a fixed report — lands as a definition, never engine code (HYLLA §1).
- Item 4 (an audit agent that splits the fault) is in [U3](#u3): under DL-467 Hylla builds no auditing agent.
- **Missing to decide:** No cost estimate for any of the three.
- **Card:** `35a6123d`.
- **On the board:** card 373fff9b item 12 asked this (was card 35a6123d, now closed; idea 4 is settled by DL-467). Ruled: settle in the walkthrough (DL-535 item 8).
- **Your answer so far:** "those are supposed to be in the prototype board. They are connected to things in there." (2026-10-05) — settle in the walkthrough, linking each idea to the decisions it touches (DL-535 item 8).
- **Unblocks:** nothing waits on it — it can be answered any time.
- **Note:** per your answer (DL-535 item 8), item 2 (an orchestrator that builds workflows at run time) also touches [I8](#i8), [L5](#l5) point 5 and [U4](#u4); item 1 touches [S1](#s1) and [S6](#s6) ('even with no project open').
- **Shapes:** [A7](#a7)

<a id="o3"></a>
### O3 · The two demos (board Q10 a)

- **In short:** What is asked: are the two research demos (a new security bug found through dependencies; a new connection across math papers) still required before release?
  - 1 CODE: pull a real Python library, follow every dependency down to the leaves, and find a real, previously unreported security bug, proven by static, dynamic and runtime runs. Agents agreeing is not proof.
  - 2 PAPERS: 15-20 papers, about half maths; find a new connection that is in no paper's references, confirmed by several models.
  - DL-159 made them MVP proof. A later MVP list (DL-403 item 11) does not name them.
  - DL-159's third demo (Hylla's graph matches or beats graphify) is required anyway by DL-348 item 9.
- **Words used:**
  - *release-blocking card*: a board card that must be done before release.
  - *graphify*: The code-graph tool Hylla uses for now and must match or beat.
  - *vulnerability join*: Hylla finds a weakness by joining existing scanner findings (SARIF) across code and its dependencies, never by detecting it again itself (HYLLA §1).
  - *concept mapping*: grouping ideas from different papers or code that mean the same thing (embeddings first, then a model's yes/no per pair).
  - *board build / board push*: the one board-and-projects build (DL-438 item 6).
- **Options:** **a** yes: two release-blocking demo cards, outside this board build · **b** no: they stop blocking release.
  - *Means (a, Rec):* Both demos stay MVP proof.
  - *Costs (a):* Large: both are research runs.
  - *Opens or blocks (a):* Needs the vulnerability join and concept mapping, neither in the board push.
  - *Means (b):* They stop blocking release.
  - *Costs (b):* None.
  - *Opens or blocks (b):* MVP proof rests on DL-403's list alone.
- **Rec: a.** Yes: two demo cards that block release (DL-159), outside this board build: a code vulnerability found through the dependency graph, and a new connection across math papers. All three planning agents agree.
  - *Why:* 'They are what Hylla is for' (card 638fd7cd a).
- **Missing to decide:** no size estimate for either demo.
- **Card:** `638fd7cd` a.
- **Answered a (DL-535 item 2)**, card 373fff9b item 6: both demos are release-blocking MVP. Cutting one needs a new ruling.
- **Unblocks:** Release: whether two research demos must be done before release.
- **Shapes:** none

<a id="o4"></a>
### O4 · Code formatting (board Q33)

- **In short:** What is asked: make code formatters declared, editable rows later, and fix the wrong Rust edition now?
  - **One answer settles both** this box and board card Q33 (`235c7439`). Answer in either place.
  - How the editor picks a code formatter.
  - Today: a fixed list of eight formatters is compiled into the app (Biome, Prettier, Ruff, rustfmt, gofmt, clang-format, shfmt, zig fmt). No test proves formatting works. Settings live in the app's own preferences file, not settings.db.
  - Bug now: Rust formatting is forced to edition 2021 (externalFormat.ts), but the workspace and rustfmt.toml say 2024; only app/src-tauri and mobile/src-tauri are 2021.
  - Why: Hylla hardcodes nothing (HYLLA §1).
- **Words used:**
  - *formatter*: A program that tidies code layout, run on save if you turn it on.
  - *edition*: The Rust language version a crate is written in; formatting rules differ.
  - *declared rows*: Settings entries you can edit, add or delete, like language servers already are.
- **Code:** `rustfmt --edition 2021` is compiled ([externalFormat.ts](app/src/modules/editor/lib/externalFormat.ts)). Editions are mixed: the root workspace and `rustfmt.toml` say 2024; app/src-tauri and mobile/src-tauri are 2021.
- **Options:** **A** formatters become settings rows you can edit, like language servers already are (declared rows) · **B** keep the fixed list and prove it works · **C** remove formatting from MVP.
  - *Means (A, LATER; fix the edition now, Rec):* Formatters become declared rows with today's eight as editable defaults; fails loud if missing. The edition is taken from the file's own crate (or the flag dropped so rustfmt.toml decides).
  - *Costs (A):* Medium later; the edition fix is small.
  - *Opens or blocks (A):* Ends a compiled list.
  - *Means (B):* Keep the list, and add a real-app test that proves it works.
  - *Costs (B):* Small.
  - *Opens or blocks (B):* Keeps a hardcoded list.
  - *Means (C):* Remove formatting from MVP; hide the setting.
  - *Costs (C):* Small.
  - *Opens or blocks (C):* No formatting in MVP.
- **Rec: A, LATER.** After MVP, formatters become settings rows you can edit, with today's eight as defaults. Now, fix the wrong Rust version setting (edition): take it from the file's own package (crate), or drop the forced flag so the repo's `rustfmt.toml` decides; never a second fixed value in code. All three reviewers agree.
  - *Why:* A meets 'hardcodes nothing' the same way language servers do; it is not MVP-critical, but the edition bug formats wrongly today.
- **Card:** `235c7439`.
- **Answered (DL-535 item 4)**, card 373fff9b item 9: the 8 compiled formatters STAY for now. Whether they become declared rows is decided before release, on the prerelease checklist (card 8872709e). This differs from the Rec "A, LATER".
  - Still open: the rustfmt edition bug (`externalFormat.ts` forces 2021; the workspace is 2024). The ruling does not cover it.
- **Unblocks:** The rustfmt edition fix now; formatters as editable settings later.
- **Depends on:** [Q1](#q1) — Q1 a also governs formatters, set up the same way as language servers.
- **Shapes:** none

<a id="o5"></a>
### O5 · When to talk projects (board Q14)

- **In short:** What is asked: close board Q14 ('when do we talk projects'), because this planning file is that talk?
  - Board Q14 asked when to talk through projects and branches.
  - That talk is this planning file, so the question is overtaken.
- **Rec:** close it; this file is that talk.
  - *Means (close it, Rec):* Close the card.
  - *Costs (close):* None.
  - *Opens or blocks (close):* Nothing to build.
  - *Means (pick a time):* Keep it open: a time, 'after install', or 'you propose'.
  - *Costs (pick a time):* None.
  - *Opens or blocks (pick a time):* A second place asking the same thing.
  - *Why:* This file is that talk.
- **Card:** `bf15d283`.
- **Unblocks:** No build step: it closes board card Q14.
- **Shapes:** none

<a id="o6"></a>
### O6 · Comparison extras

- **Updated 2026-10-06 — only C6 is open:**
  - **C7 is overtaken.** DL-549 supersedes DL-342 item 1 and DL-393 item 2.
    - Apple push (APNs) is sent by the desktop with your token key.
    - ntfy is deprecated. It keeps working beside APNs and is switched off only after the gates pass: seen at home, on cellular, locked and closed, plus an over-the-air TestFlight update.
    - It is removed after a full day on APNs alone, and you approve the Mac clean-up list.
    - So c7a and c7b below are moot.
  - **The memory-file delete is done** (DL-535 item 7).
  - **For C6:** "agents message only through the board" is a shipped default definition and suggested practice, never hardcoded (DL-534 item 2).
  - **ntfy lines in this file are tagged for removal:** TestFlight Gate 5 (card d85db667) lists "the ntfy parts of PLANNING.md". Today they sit only in this box. Backlog card f80ee603 owns the strip. [ntfy: remove after Gate 5]
- **In short (as first written):** What is asked: three leftovers: drop the long-poll backup (C6)? Does the ntfy wake-up push (DL-393) beat foreground-only alerts (DL-342) (C7)? Delete two old memory files that hold expired secrets?
  - Three leftovers from the Tillsyn comparison. Answer each.
  - C6: an old design had agents ask the server again and again for news (long-poll, DL-10). DL-439 item 1 says an agent 'is told at once and does not have to poll'. Keep long-poll as a backup? Rec: channel only.
  - C7: DL-342 item 1 says phone alerts arrive only while the app is OPEN. DL-393 item 2 later allows a wake-up push through ntfy.sh. Neither names the other. Which stands? The log's rule: the higher DL number wins. Rec: DL-393 wins.
  - Delete: two old Claude memory files hold expired login secrets (expired 2026-04-18) in plain text:
    - `drop_1_5_auth_bundle.md`, in a Tillsyn project's Claude memory folder;
    - `project_drop_1_auth_state.md`, in another Tillsyn project's Claude memory folder.
  - **Needs you** on the delete: it is outside the repo and cannot be undone. No Rec; your call.
- **Words used:**
  - *Foundation, Path, Person*: the three planning agents that argued each decision (also called debaters, designers or reviewers here). Foundation wants the fewest fixed rules, Path the shortest road to daily use; Person speaks for you, on Mac and phone.
  - *long-poll*: an agent keeps asking 'anything new?'.
  - *channel*: Claude Code's way for Hylla to push a message straight to an agent.
  - *harness*: the agent program Hylla launches; MVP is Claude Code only (DL-417).
  - *ntfy*: a notification relay, deprecated (DL-549); Apple push is on (DL-588 item 2), and ntfy goes once Apple push is proven.
  - *wins by number*: In the decisions log, a higher DL number overrides an older one it contradicts.
- **Clash C6** long-poll against "does not have to poll" (DL-439): Foundation keeps long-poll only for a harness without channels; Path and Person: channel only.
- **Clash C7** phone notices foreground-only against background push. All three: DL-393 wins by number.
- **Memory-file delete** (two Tillsyn-era files with expired secrets): destructive and outside the repo. **Needs your yes.**
- **Options:**
  - **c6a** C6: channel only, recorded. No long-poll backup.
    - *Means:* Agents are told only through the channel; nothing polls.
    - *Costs:* None.
    - *Opens or blocks:* A harness without channels has no way to be told; MVP is Claude Code only (DL-417).
  - **c6b** C6: keep long-poll as a backup for a harness without channels.
    - *Means:* Foundation's position: a second way for agents to get news.
    - *Costs:* A second path to keep.
    - *Opens or blocks:* Ready for other harnesses after MVP.
  - **c7a** C7: DL-393 wins; the background push stands.
    - *Means:* The phone can be woken with the app closed.
    - *Costs:* None to rule.
    - *Opens or blocks:* Note: the phone sender ships turned off until you declare ntfy (card 4ddd4ca6).
  - **c7b** C7: DL-342 wins; alerts only while the app is open.
    - *Means:* Alerts only while the app is open.
    - *Costs:* None.
    - *Opens or blocks:* An applet's 'notify' cannot reach a closed app.
  - **del** Delete the two memory files.
    - *Means:* The two files are removed from your home folder. Outside the repo; cannot be undone.
    - *Costs:* Small.
    - *Opens or blocks:* The plain-text secrets (expired 2026-04-18) are gone.
  - **keep** Keep the two memory files.
    - *Means:* Nothing changes.
    - *Costs:* None.
    - *Opens or blocks:* Expired secrets stay in plain text.
- **Rec: c6a.** Channel only, recorded. C7 is overtaken (DL-549, DL-588 item 2); the memory files were deleted (DL-535 item 7).
  - *Why:* Path and Person argued channel only; Foundation kept long-poll.
- **Missing to decide:** only C6 (c6a or c6b). The delete is done (DL-535 item 7); C7 is overtaken (DL-549).
- **Card:** `d53ad635`.
- **On the board:** card 373fff9b item 14 asked the delete (was card d53ad635, now closed). Done (DL-535 item 7).
- **Unblocks:** No build step: it records the channel-only rule, and the delete (or not) of two old memory files holding expired secrets.
- **Depends on:** [I5](#i5) — C6 c6a (channel only) leaves a headless agent with no way to be told if the I5 spike fails; c6b is the only written fallback.
- **Shapes:** none

---

<a id="build-order"></a>
## Build order

At most two Rust lanes and three front-end lanes at once (DL-431). Each lane cleans what it touches (DL-436 item 1) and runs its area's real tests (DL-457).
"(partial)" = only that part of the decision is needed in that wave.

**Every lane, ruled since:**
- Shows before and after with real visuals, actions and counted work; replaces stand-ins in its area with real tests (DL-546 item 4).
- Proves speed by counted work, 5-10 paired runs; time shown, never gated (DL-547 item 3).
- Same or better, never a regression (DL-548).
- Answered: two Rust lanes stay; the cap moves only after a measured 2–6 lane ladder, then your ruling (DL-600, DL-602 item 3). Front-end-only lanes build no Rust (DL-591 item 3).
- **What runs, in what order, is on the board (DL-447).**

- **In short:** What is asked: context: the order the work is built in, as waves, and which decisions each wave needs.
  - This is not a choice. It is the order of building, in steps called waves (1 to 7, then 'after dogfood'). What runs, in what order, is on the board (DL-447).
  - Each wave says which of your decisions it needs ('needs F2 B1 ...'). A wave cannot start until those are answered.
  - So: answer the Wave 1 list first (Q1 Q2 Q3 F2 F5 F7 T1 T2 S8 V1 V2 V3), then the Wave 2 list (the big one: B1-B7, B16, B17, F1, F3, F4, F6, F8, P1-P6, I1-I3, I8, L1, L2, U2, T4, T5, plus S1 in part).
  - Answered 2026-10-30 (DL-752): F2, U2, L2 and L4 (Wave 3).
  - The waves, one line each:
    - Wave 1, foundations: one storage base for every file, the function-id test (F7), the terminal list (T1), cards inside the board, style variables.
    - Wave 2, the one data step: one board file per project, people and agents, the link kinds, then one hand-run change to your stored cards.
    - Wave 3, the board you use (release point): levels and agent locks, structured recipients, the board graph view with one step into code, seen on Mac and phone.
    - Wave 4, find and be told: board search, Cmd+F, the bell.
    - Wave 5, the whole in view: the decision chain, the code review's findings as cards, the .hylla/ import, protected folders.
    - Wave 6, sharing and applets: open files across devices, phone reading and paste, applets.
    - Wave 7, the audit log: the log as a graph, with the workflow redesign.
    - After dogfood: the doc-comment fix (D3) and the code re-ingest, links from plans to code, the repeated-code finder.
  - Some ids are left out on purpose (O1-O6, D1, D2): they are policy, with nothing to build. P6 builds nothing but is now needed by Wave 2.
- **Words used:**
  - *wave*: a batch of work built together, after the decisions it needs are answered.
  - *lane*: one separate working copy of the code on its own branch, where one piece is built. At most 2 Rust lanes and 3 front-end lanes at once (DL-431).
  - *(partial)*: only part of that decision is needed in that wave.
  - *land*: merge a finished lane into main.
  - *dogfood*: using Hylla to build Hylla, for real.
  - *clean-up*: removing a second copy of code that does the same job.
- **Why:** so you can see which answers unblock the most work.

**Wave 1 · foundations** — needs [Q1](#q1) [Q2](#q2) [Q3](#q3) [F2](#f2) (answered 2026-10-30, DL-752) [F5](#f5) (partial: only the storage part that walks from many start points at once; the step into other files comes with B12) [F7](#f7) [T1](#t1) [T2](#t2) [S8](#s8) [V1](#v1) [V2](#v2) [V3](#v3)
1. **Rust A, seam** (extend `hylla-sqlite`):
   - a schema version on every database (DL-595 item 6); before release each migration is proven on a copy, run once, then deleted; an older file is refused naming its version (DL-601 item 1);
   - UUID mint fixed at source; one lock policy;
   - the table of which file holds what (store registry) and file identity; one host opener; a walk from many start points at once (set-based traversal, RM10 a);
   - the [F7](#f7) id probe on today's bage;
   - then one embedding runtime and one clock.
   - Clean-ups: three migrators, `UUID_V4_SQL` patches, `WORK_ARTIFACT_ID` and `WORK_BRANCH` ×2, the walker's silent drop.
2. **Rust B, terminal T1.** Clean-ups: `Owner::Remote`, "Yours", two lists; three rings if measured ([T2](#t2)).
3. **FE 1:** card in the board (DL-460), Markdown (DL-464), one nav store ([S8](#s8)), one refusal helper. Clean-ups: the Sheet, `ResizeHandle`, `useCardHeader`, `refusalReason`. The card in the board, Markdown, card actions and comment notices are built.
   - Ruled since: DL-580 item 1 (the four unused front-end files are deleted).
4. **FE 2:** graph updates in place; board and graph tests on the app surface.
5. **FE 3:** style variables ([V1](#v1) [V2](#v2) [V3](#v3)); no pills (DL-545); rem units with a hard-pixel count that only goes down (DL-550); the corner size confirmed in the walkthrough.
6. **FE, not yet placed:** the DL-531 board redesign ([B11](#b11)): Waiting on you as the first column, columns that reorder and hide, Trello-like phone and iPad. Placed here as a proposal; the board holds its real slot.

**Wave 2 · the one data step** (the push begins, DL-438 item 6) — needs [B1](#b1) [B2](#b2) [B3](#b3) (partial: waits inside one board; the cross-board check and the reach refusal come in Wave 3) [B4](#b4) [B5](#b5) and [Naming](#naming) [B6](#b6) [B7](#b7) (partial: kinds for all projects now; a project's own `.hylla/` changes in Wave 5) [B16](#b16) [B17](#b17) [F1](#f1) [F3](#f3) [F4](#f4) (partial: cards and board links now; code at D3) [F6](#f6) [F8](#f8) [P1](#p1) [P2](#p2) [P3](#p3) [P4](#p4) [P5](#p5) [I1](#i1) [I2](#i2) [I3](#i3) [I8](#i8) [L1](#l1) [L2](#l2) (answered 2026-10-30) [U2](#u2) (answered 2026-10-30) [T4](#t4) [T5](#t5) [P6](#p6) (what 'branches or spaces' meant: it shapes P1, L1 and K9) [S1](#s1) (partial: whose active project a terminal falls back to)
1. **Rust A, schema:**
   - per-project board files; `projects` (with resources), `people`, `agents`, `stores` tables; `Author`; kinds and fields;
   - board edges in their own family ([B4](#b4)); the verbs blocked by, DEPENDS ON (name per [B5](#b5)), plans, made, `moved-to`;
   - anchors with their states; DEPENDS ON to code nodes if the F7 probe passed; today's `refs` converted;
   - comments on an anchor; UUID columns on work nodes and edges (ruled DL-595 item 6; work half unverified); the `board_for` handle;
   - all four unscoped reads removed; three `developer` constants and the shared `orchestrator` author gone; `Board::fold` deleted.
   - Then ONE hand-run data step on your cards, copied aside and compared (DL-445 item 4).
   - RULED (orch, DL-337 item 10): this step does not wait for [T7](#t7), [U1](#u1) or [U6](#u6). Retiring the board's run record is a second data step, in Wave 7.
2. **Rust B:** the link lane (DL-422 reconnect, keepalive).
3. **FE:** one terminals list and names (DL-462), with [T4](#t4) [T5](#t5); the phone view (DL-458).

**Wave 3 · the board you use — release point** — needs [L3](#l3) [L4](#l4) (answered 2026-10-30) [L5](#l5) [I4](#i4)-[I7](#i7) [B8](#b8) [B10](#b10) [B11](#b11) [B12](#b12) [B14](#b14) [S1](#s1) [S7](#s7) [B3](#b3) (partial: the cross-board cycle check and the reach refusal, with [L3](#l3) and the walker's cross-file hop) [S4](#s4) (partial: what a tap on a link into another project does, for the B12 opener) [U3](#u3) (partial: the engine stops judging)
1. **FE:** your card actions (DL-414 item 4) on shared cores; blockers shown, refused moves named; projects panel, marker, `Mac: ● bage [Go]`; board graph view with one step into code, and the node opener; the Send guard.
2. **Rust A:** levels and pins, after the `--mcp-config` spike; board embeddings offered in the tutorial, off by default, embed on search (B14) (DL-531 item 6); the engine stops judging ([U3](#u3) item 2).
3. **Rust B:** structured recipients with receipts, after the channel spike, shipped together with projects and levels; no flat interim release (DL-643).
4. **Acceptance, seen on Mac and phone:**
   - the header path line; a card showing its links in words;
   - Send naming target and project; a refused move naming its blocker;
   - with board embeddings turned on, a failed embed shown loudly, and a later search that falls back to keyword plus what did embed, with a warning ([B14](#b14));
   - one tap from a card into the function it depends on (its file only while F7 holds code links back, said on screen);
   - an agent goes from a card to that code in one MCP call, through the real MCP server;
   - nothing silently capped.

**Wave 4 · find and be told** — needs [B15](#b15) [S3](#s3) [S4](#s4) [S5](#s5) [S6](#s6) [T8](#t8)
1. One board search call, MCP and app, keyword only while embeddings are off (DL-531 item 5); Cmd+F with chips and scope line.
2. The bell (comment notices and escalation are built; notices kept with no hidden limit, DL-614); phone notices through Apple push, ntfy deprecated behind the DL-549 gates; silent-command notices (DL-448).

**Wave 5 · the whole in view** — needs [B13](#b13) (partial: the chain without run totals; total work joins in Wave 7) [Q4](#q4) [P7](#p7) [P8](#p8) [P9](#p9) [T9](#t9)
1. Decision chain at file level; plans and made side by side on the card.
2. Findings imported as cards.
3. `.hylla/` import; machine files moved; protected folders for agents.

**Wave 6 · sharing and applets** — needs [S2](#s2) [B9](#b9) [T3](#t3) [T6](#t6) [T10](#t10) [A1](#a1)-[A6](#a6) [S9](#s9) [U1](#u1) (partial: a, b or c, which A3's case rests on)
1. Shared open files; typed card text shared live; stale edits refused with text kept (DL-635).
2. Phone reading with real Claude Code, full history via `alacritty_terminal` (DL-534 item 3); phone paste; the smaller terminal items.
3. Applets: device probe → storage, scheme, frame → examples and templates.

**Wave 7 · the audit log** (with the workflow redesign) — needs [U1](#u1) [U3](#u3) [U4](#u4) [U5](#u5) [U6](#u6) [U7](#u7) [T7](#t7); the decision chain's total work from runs ([B13](#b13), DL-466 item 7) joins here
1. Per-project audit log as a graph, append-only; event log moved in; one run record; search fields; an example judging definition if you say so.
2. **RULED (orch, DL-337 item 10):** a second data step, here in Wave 7, retires the board's run record (`work.run`, `step_of`; [T7](#t7) 1a). Wave 2 does not wait for T7, [U1](#u1) or [U6](#u6). DL-445 item 4 allows one data step per schema change.

**After dogfood** — needs [D3](#d3)
1. Board Q21 lands and the [F7](#f7) probe re-runs; corpus UUID columns at that re-ingest (ruled DL-595 item 6; work half unverified).
2. Plans and made links to graph nodes (DL-466 item 5); the far hop into nodes; chain to code dependants.
3. The repeated-logic detector, benchmarked on the imported findings.

**No wave, on purpose:** [O1](#o1)-[O6](#o6), [D2](#d2) are decisions or policy with nothing to build here. **Not yet in a wave, each needs a slot:** [F9](#f9)-[F11](#f11) (planned in the session), [P10](#p10) (after projects), [P11](#p11) (with valv), [B19](#b19) (MVP, DL-571; probes first), [B20](#b20)-[B22](#b22) (with the board view), [B23](#b23) (nesting requirements ruled DL-642/665; place its lanes in Wave 3; activity lifting and field storage remain open), [T11](#t11) and [T12](#t12) (with valv's research and the prototype talk), [A7](#a7) (the prototype session), [V4](#v4) (ruled; with the DL-606 and DL-615 layout work). [B18](#b18) (a card linked to a GitHub issue) and [P12](#p12) (accounts per project) get a wave only after the talk. Section [K](#sec-k) (valv) is MVP and Hylla's MVP waits on it (DL-621 item 1); it gets a wave after the walkthrough decides what valv is and isn't (DL-621 item 5). [P13](#p13) is answered (DL-623 item 2); its wave comes after the channel's shape is planned. Applying the declared address is also what valv needs.
**[D1](#d1)** now has its own build: the scheduled GitHub workflow (card 924816fc "NEXT LANE"), outside the waves.

---

<a id="already-decided"></a>
## Already decided — do not reopen

- **In short:** What is asked: context: rulings already made (do not reopen), plus the rulings this file asks you to change, and what is not proven.
  - Mostly not a choice. It points at what you already ruled, so nobody asks it again.
  - Part 1, Today: every ruling is in the [decisions log](docs/MVP_DECISIONS_LOG.md). Resolve by DL number; the newest wins. This file keeps no copy.
    - Card 373fff9b ("14 open questions in ONE place") is answered (DL-534, DL-535) and in Running. The questions still open sit on separate Waiting-on-you cards, on the board, column Waiting on you.
  - Part 2, Earlier, still binding: 11 older rulings this plan must keep: projects are not cards; own level and below; explicit recipients through the live channel (DL-439, DL-636); you make and send cards; scoped board reads; blockers refuse and name themselves; audit per project; Hylla builds the graph; the system agent's own board; one data step per change; adding columns from the app later (reordering and hiding is ruled, DL-531).
  - Part 3, Rulings this file asks you to change: THESE NEED YOU. Each is decided in its linked decision:
    - P1 (DL-294); B1 (DL-348 item 18); I8 (DL-413 item 3);
    - L1 2-yes (DL-438 item 1);
    - Answered 2026-10-30, recorded in DL-752: F2 b + c and U2 (DL-301: user-chosen shards and stores, linked without copying; not-ingested papers linked by address or path); L2 (DL-438 vs DL-423: the top agent works across branches by default, declared per project); L4 (DL-438 item 1: nesting defines default reach, across branches).
    - P8 c (DL-465 item 2); S6 w-yes (DL-462 item 4); A3 a (DL-466 item 1); U6 yes (HYLLA §1);
    - U3 (SPEC INV-209 / 215); B12 e2a (DL-467 item 5, narrowed for a time, only if the F7 test fails).
    - P12 c (DL-164, for listed account-folder names).
    - Gone since: K4 (DL-624 items 2 and 8 rule it); P13 (DL-623 item 2 includes the ChatGPT sign-in route).
  - Also in Part 3, only if you pick that option:
    - T3 (DL-361); T4 (DL-462 item 1); B4 2-no and F7 b (DL-467 item 2); B3 c2 (DL-467 item 1);
    - P2 a and P5 b (DL-419 item 1); P7 b (DL-465 item 1); P8 b (DL-465 item 2); F8 b (DL-336 item 3).
    - Gone since: K7 c (you chose a, DL-626 item 3); L5 2b and 3b (you chose 2a and 3a, DL-534 item 7); O1 2-yes (the Recs stand, DL-534 item 8); O6 C7 (DL-549); B14's options (you ruled it, DL-623 item 4 and DL-625 item 4).
  - **Clashes to settle (new, 2026-10-06). Each needs you:**
    - Hover: DL-469 item 3 and DL-471 (nothing on hover on graph nodes) vs DL-523 item 3 ("Hover lights the chain with a small popover"). By number DL-523 is newer and wins (HYLLA: resolve by DL number, most recent wins), but it names no supersession and contradicts your words, so confirm. Your words, 2026-10-02: "let's remove hover as a thing in our graph ... we won't have it."
    - Enrichment target: DL-498 item 1 (full enrichment, mean under ten minutes) vs DL-548 item 2 (under 20 minutes). By number DL-548 wins; confirm whether "mean under ten" still stands as a goal.
    - **Container summaries — your walkthrough with planner:** settle container treatment in enrichment/summary mode (HYLLA §1, DL-328 vs DL-348 item 6). This question does not block structural or embeddings-only ingest: structural embeds nothing; embeddings-only embeds eligible units' own content, never containers. This does not settle what containers embed once summaries exist.
    - **Anchor and interstitial rows — walkthrough question, not a ruling:** orch's self-ingest audit reports many rename-bookkeeping anchor rows and gap-text pieces. Whether these should remain separate graph nodes touches the ingest model; bring that choice to you alongside container summaries, not silently change it.
    - The status word: DL-406 "Needs you" vs DL-531's column "Waiting on you" ([B7](#b7)).
    - Card title prefixes Q:/N:/C: (your chat words; no DL) ([B7](#b7)).
    - Your routing channel (DL-623 item 2, "we build the channel and infrastructure") vs HYLLA §1 "Hylla builds NO LLM infrastructure". DL-623 names no amendment of HYLLA §1. For orch ([P13](#p13)).
    - Settled since: valv on the phone (DL-553 item 3 vs DL-349 item 4), by DL-626 item 1 ([K11](#k11)); RM34 binding (6a) at MVP, by DL-624 item 3 ([K1](#k1)).
  - **Speed targets side by side** (for the record, not a clash on ingest):
    - DL-494 item 2: a Hylla-sized structural ingest about 2 s, never over 10 s.
    - DL-498 item 1: cold structural ingest never over one minute; full enrichment mean under ten minutes; a first full ingest never over forty minutes.
    - DL-548 item 2 (amended by DL-586): a real repo's structural ingest never over 60 s, "should be far faster"; enrichment under 20 minutes.
    - DL-586: structural speed is measured on Hylla's own main at a pinned commit, warm; embedding and enrichment speed on the fixtures only.
    - DL-603: language servers stay warm for open projects, one per workspace, in parallel.
    - **Your ingest goals:** initial ingest of a clean Hylla repo under five minutes, including embeddings; branch updates under three minutes; robust and fast under high load. Report structural and embedding time separately. These are goals to measure, not achieved timings, silent caps, or replacements for the full-summary enrichment targets above.
    - Measured timings live on the board, not here.
  - **Self-ingest audit findings — orch's report, not rulings or planner-verified measurements:** detail and evidence on board card `83a8fde5` ("LANE NEXT: Hylla self-ingest").
    - No TOML declaration is live: MCP `hylla_link_corpus` refuses its retired `thresholds_toml` and `models_toml` arguments and reads the `models.<algo>`, `providers.<id>` and `concepts.analogy_policy` settings rows (DL-631 item 5). The CLI `--config` and the desktop app's `desktop-settings.toml` are refused by name; the benchmark harnesses take JSON settings rows.
    - The head-to-head has keyword and vector arms, but no scored `hylla_query` or `graph_nav` arm. A 20-question Hylla-repo key exists at `docs/evidence/benchmarks/graphify-h2h/key/`: file-level only, no impact questions, scored only against graphify. The earlier claim that no key exists is withdrawn.
    - Orch reports no completed embeddings self-ingest: the September 19 attempts were blocked on `typescript-language-server` finding no valid TypeScript installation. Structural success is not embedding evidence.
    - Of the reported 1.66 million nodes, orch attributes 57% to unwanted evidence/generated data, 47% to rename-anchor rows and 27% to interstitial gap rows. These categories overlap; do not add the percentages. One evidence `pnpm.json` produced about 475,000 nodes. Product Rust under `app/src-tauri` and `mobile/src-tauri` was wrongly excluded. The estimated 190,000–230,000 appropriate units is not a measured clean ingest.
    - Under load, orch reports that rust-analyzer withdrew its ready signal and empty answers were accepted, losing call edges (board card `9880c5c2`). Readiness and edge completeness need proof under load, not just a fast exit.
    - These findings inform the walkthrough; they do not authorize a changed ingest model or prove a fix shipped.
  - Not yours to answer: B17 (DL-10 / DL-312). The newer DL-336 item 5 already wins by number, so the orchestrator may record it (DL-337 item 10).
  - Part 4, Not proven: 8 things nobody has run yet, so treat them as guesses: agents' Hylla tools with the live channel on; whether function ids survive a re-read (F7); finding links back across many board files; how many terminal notices you would get; that every artifact has a file node at its address; whether anything reads board links by their broad label; who reads the board's run record (T7); every size.
  - Part 5, Not read: what the writers did not check: some research files in full, the debaters' positions (never saved), older board card quotes (cards cited on 2026-10-06 were read through the board MCP), and most front-end file-and-line claims.
  - Read Part 3 first.
- **Words used:**
  - *supersede*: a new ruling replaces part of an older one. It must name what it replaces.
  - *binding*: still in force.
  - *SPEC INV-n*: a numbered rule in SPEC.md, the detailed design.
  - *not proven*: nobody has run it to check.

**Today**

Every ruling is in the [decisions log](docs/MVP_DECISIONS_LOG.md): resolve by DL number; the newest wins. This file keeps no copy of them.

**Earlier, still binding**
1. A project is not a board node (DL-419 item 1); applets are MVP projects (DL-419 item 4, DL-343 item 3).
2. Own level and below; UUID plus reusable name; one push (DL-438).
3. Explicit recipients through the MCP channel, never typed into a terminal; receipts (DL-439). Only the picker or `to` field routes; body text never does (DL-636).
4. You make, move and send cards to structured recipients; it blocks release (DL-414 item 4, DL-636). Ended-recipient recovery and dependent blocking follow declared permissions and resolution conditions.
5. Board queries scoped like corpus queries (DL-423 item 6).
6. Blockers refuse the move and name themselves (DL-424). Nothing open disappears (DL-426).
7. Audit per project (DL-301), until a new DL says otherwise. DL-301's per-project corpus is replaced by your [U2](#u2) answer (2026-10-30): users choose shards and separate stores, linked without copying.
8. Graph construction is Hylla's (DL-402 item 2). Hylla picks no embedding model (DL-161).
9. The system agent has its own board and log (DL-450 item 4).
10. One data step per schema change, backed up (DL-445 item 4). work.db and settings.db are backed up before MVP on a schedule, location and count declared (DL-595 item 3).
11. Columns from the app: LATER (card `dbd81b09` item 1). Board Q24's NOW/WAIT: NOW, built (`07a9ad68`).
    - **Partly superseded by DL-531 items 1-3:** you reorder and hide columns on every device, and Waiting on you is the first column. LATER now covers only ADDING or declaring new columns from the app: columns are yours to add, rename, reorder, hide and remove, with Drafts as a default (DL-568); the board MCP makes each change only with your "yes" answer (DL-596 item 2, DL-597 item 1); whether an app screen can is not checked.
    - You want configurable columns, e.g. a separate notices column. Every question, note, attention and status card meant for you stays in Waiting on you only while it needs your answer or action; the orchestrator then moves it to where its work is (DL-561; your words: "they go in the waiting for you column so I can see them").

**Rulings this file asks you to change** (each needs a new dated DL naming what it supersedes)
- DL-294's "second store" clause, for project name, root and colour — [P1](#p1).
- DL-301's "only WITHIN a project" ids — [F2](#f2); DL-301's per-project corpus — [U2](#u2). Both answered 2026-10-30 (DL-752 item 4): identity survives store placement; users choose shards and separate stores.
- DL-348 item 18, one `work.db` — [B1](#b1).
- DL-413 item 3, the shared `orchestrator` author — [I8](#i8).
- DL-438 item 2 vs DL-423 item 6, `main` as the root level — [L2](#l2). Answered 2026-10-30: the project's top agent works across the branches by default; its name and reach are declared per project (DL-752 item 5).
- SPEC INV-209 and INV-215, which judge — [U3](#u3).
- DL-467 item 5 narrowed for a time: if the F7 test fails, card links reach only the file until D3 — [B12](#b12) e2a (the Rec).
- DL-438 item 1, own level and below: a new rule beside it, access handed down may only get narrower — [L1](#l1) 2-yes (the Rec).
- DL-438 item 1, for sub-projects — [L4](#l4). Answered 2026-10-30: hierarchy and nesting define default reach; an agent may act on everything below its level, across branches; users narrow or widen reach in workflows and settings, and lagom enforces it (DL-752 item 6).
- DL-462 item 4's bracket, 'never the whole system': Widen may still reach all your declared projects — [S6](#s6) w-yes (the Rec).
- DL-465 item 2, the import list: each applet's description file (manifest) added — [P8](#p8) c (the Rec).
- DL-466 item 1, every store but settings is a graph: an applet's own saved data stays outside it — [A3](#a3) a (the Rec).
- HYLLA §1, audit of 'every spawned agent': widened to agents you start in a terminal — [U6](#u6) yes (the Rec).
- No longer asked: DL-206 item 4, "Env is the LAST HOP regardless". DL-624 item 8 rules it: it stands until valv ships, then applies only to keys valv does not hold ([K4](#k4)). SPEC INV-205's value source needs the same change; for orch.
- Only if you rule it:
  - DL-361 (phone takes size on open, [T3](#t3));
  - DL-462 item 1 for agent terminals ([T4](#t4));
  - DL-467 item 2 narrowed to files until D3 ([B4](#b4) 2-no, [F7](#f7) b);
  - DL-467 item 1, BLOCKED BY points only at board items: a capacity group as a label ([B3](#b3) c2);
  - DL-164, names only: a stored folder path for listed account-folder names ([P12](#p12) c).
- Declined by your answers, so no longer asked: L5 2b and 3b (DL-534 item 7); O1 2-yes (DL-534 item 8); valv as the whole watcher ([K7](#k7) c; DL-626 item 3 chose a).
  - DL-419 item 1: folder-only projects ([P2](#p2) a); a project as a board node ([P5](#p5) b);
  - DL-465 item 1, settings.db the one truth: a settings file per project ([P7](#p7) b);
  - DL-465 item 2 narrowed: no taxonomies in the first import ([P8](#p8) b; out: DL-491 item 4 keeps taxonomies);
  - DL-336 item 3, no work data in the code graph: comments stored there ([F8](#f8) b).
- The orchestrator may record, no answer needed: DL-10 / DL-312 "kanban-as-pure-fold", replaced by the newer DL-336 item 5 — [B17](#b17).

**Not proven, across this file:**
- `--mcp-config` with the channel; headless channels.
- Code-id stability after the doc-comment change ([F7](#f7) probe). Renames keeping the first id are built.
- That Claude Code under Hylla's floor signs in from a non-default `CLAUDE_CONFIG_DIR` ([P12](#p12)).
- Reverse lookup over many board files.
- Terminal notice volume.
- That every artifact mints a `file.Source` node at its path id.
- Whether any reader walks work edges by family.
- Who reads `work.run` today ([T7](#t7)).
- Every size.

**Not read or not re-checked:**
- By the first writer: the four `research-*.md` files in full, the Tillsyn refresher bodies, the applet synthesis and `findings.md` bodies; their facts arrive through the `whole-*` files and the three designs. The [BD] and [PL] sections cited here were checked against those files by an independent check.
- The debaters' positions have no saved file, so they cannot be checked.
- In the correction pass: board card ids and card quotes (the board read was refused then; cards cited in the 2026-10-06 sync were read through the board MCP); the [C] and [R] section references; most app/src file:line claims outside spot checks.

---

<a id="your-answers"></a>
## YOUR ANSWERS

Type after each `>`. "ok" accepts the Rec. The rest: "ok" or object.

**Foundation**

[F1](#f1) — **Needs you** · question 1: a a direct link into the other file, or b (Rec) a link to a local anchor node that holds the far address (does that count as "an edge across databases")? Question 2: t-yes (Rec) the anchor keeps a last-seen title, or t-no address only?
> 

[F2](#f2) — **Answered 2026-10-30 (DL-752): b + c** · the address names the thing, never the file; users choose database shards and separate stores; content links across stores without copying; logical target identity and its version, git, snapshot and window information survive store placement; cross-corpus concept connections work across shards, locally and in the organization design. A paper not yet ingested is linked by its address or path, shown as not ingested, and ingested later by core on request. Core ingests exactly the version it was given; a user-sent file is trusted by default; a web fetch asks first.
> 

[F3](#f3) — **Answered 2026-10-30** · current code, marked "changed since linked", with the earlier version one action away, like git; follow renames and moves; made links and audit links keep the old version. A card is a work order, not code: a code change never versions an unchanged card. Code and card history are always visible to the person and to agents.
> 

[F4](#f4) — **Needs you** · 1a: version-id columns on cards and board links in the one data step, code at the board Q21 re-ingest; 2a (Rec): code summaries that re-ingest does not touch must survive, or 2b: write them all again?
> **2a** ruled · [F4](#f4) · 2026-10-04, DL-485 item 5 (re-ingest is always incremental); question 1 still needs you

[F5](#f5) — grow today's walker (neighbourhood); count the link ends it cannot find, never skip them silently
> 

[F6](#f6) — link kinds stay fixed; you declare card kinds
> 

[F7](#f7) — test now that a function keeps its id when its file is read again; again at board Q21
> 
→ partly done: renames keep the first id; an unchanged re-ingest keeps the graph identical. The probe after D3 is still owed.

[F8](#f8) — a comment on code is stored as a board comment, linked to an anchor
> 

[F9](#f9) — a change shows everything it affects: how far does "affected" reach, what does the agent get, and does a merge refuse until each affected consumer's tests pass? Until Hylla does this: every lane brief names the consumers of the code it changes (from graphify) and runs their tests
> 

[F10](#f10) — every branch and workflow gets its own always-current graph: how fresh is "current", where does freshness live, who checks use? Rec: discuss in the session: freshness proved per answer; a stale graph refuses
> 

[F11](#f11) — summary validity and contributing context (DL-666/667/668): full configurable checker policy is MVP. Confidence means certainty in the verdict; reuse requires evidence and a confident still-valid result meeting the user's threshold. Otherwise declared policy regenerates or escalates; the editable default regenerates. No model/number chosen. Propagation stopping, contribution selection, external-use caching and temporal representation remain in discussion. Immediate structural/content embeddings do not wait on it.
> 

**Projects**

[P1](#p1) — **Needs you** · a real projects table in settings.db that Hylla's core can read; a new ruling amending DL-294
> 

[P2](#p2) — folder, artifacts, or both
> 

[P3](#p3) — stored parent from folders
> 

[P4](#p4) — each artifact entry names its branch
> 

[P5](#p5) — resources on the project; cards link to them by DEPENDS ON (name: B5)
> 

[P6](#p6) — **Needs you** · "branches or spaces": a (Rec) you meant git-style branches for any work, and 'space' is not a separate idea · b you meant something else (say what)?
> 

[P7](#p7) — a repo's settings become project rows laid over your global ones; ask first; a repo's agent limits can only narrow
> **a** ruled · [P7](#p7) · 2026-10-04, DL-491 item 4 (your local settings win, not the project)

[P8](#p8) — **Needs you** · all five kinds in DL-465 item 2, plus each applet's description file (applet manifest)
> **a** ruled · [P8](#p8) · 2026-10-04, DL-491 item 4 (plus skills and project defaults); c (applet manifests) still needs you

[P9](#p9) — Context7 check, then move machine files
> 

[P10](#p10) — once projects exist, how does a card's file move out of `.hylla/attachments/` (or get deleted) without breaking the card? First thoughts: a "Move…" and "Delete…" action on the attachment (a), plus a CLI/MCP command (b); discuss in the walkthrough, build after projects
> 

[P11](#p11) — secrets: questions 1 and 2 answered by DL-624 (valv the only key holder; one stored copy per key, mapped per project, level, space, agent or applet with your approval; RM34 binding MVP (ruled, DL-624 item 3); only short-lived minted keys later). Still to discuss: sources, rotation reminders, Linux
> 

[P12](#p12) — **Needs you** · which Claude account a project's agents use. Not built today. b (Foundation): a profile maps the agent's `CLAUDE_CONFIG_DIR` to a variable you export, names only, keeps DL-164 · c (Code, Person): store a folder path for listed account-folder names in your local settings only (amends DL-164) · a: one account per Hylla launch, as a labelled stopgap. A live sign-in check comes first
> 

[P13](#p13) — Answered on card 0ed8797b item 3: Hylla builds its own routing channel, modelled on opencodex. Its requirements (card 0ba2de31) are in the box. Walkthrough: "no CA intercept" against valv's local CA
> **own routing channel; ChatGPT sign-in included; users follow each endpoint's terms; MVP harness Claude Code only** ruled · [P13](#p13) · 2026-10-12, DL-623 item 2; **opencodex's known costs are "things we need to improve upon when adapting and making the similar, but hylla version"** your words · card 0ba2de31 (relayed by orch; no DL yet); **opencodex is a temporary tool on your machine, not a Hylla dependency; learn from it and OrcaRouter, depend on neither** relayed by orch with the same answer; no DL yet

**Levels**

[L1](#l1) — **Needs you** · project › sub-project › branch › card; "the way Tillsyn did it" = the Go ancestor walk?
> **a** chosen · [L1](#l1) · 2026-10-03 01:01

[L2](#l2) — **Answered 2026-10-30** · the project's top agent works across the project's branches by default. The user may choose its name and change its reach per project, in workflows and in the declared .hylla project and local JSON settings. Lagom enforces the declaration. Main versus a project root is engineering when the granted reach is identical.
> 

[L3](#l3) — a (Rec): the permission package (lagom) locks each agent's project and level; the board code checks every read and write (reach()); code opens the board only by naming project and branch; the four reads with no filter are fixed
> 

[L4](#l4) — **Answered 2026-10-30** · hierarchy and nesting define default reach: an agent may act on everything below its level, across branches. Users can change that reach in workflows and settings; lagom enforces what they declare. A single query's scope and access enforcement stay separate; a link or shared store never grants access.
> 

[L5](#l5) — **Needs you** (point 5) · Rec 1a + 2a + 3a + 4a + 5a: the terminal's folder sets the level; no reading one level up; no reading a sibling branch; you see everything; starting an orchestrator in a Hylla terminal is your approval (or 5b: an explicit yes for each)
> **1 both, 2a, 3a, 4a** ruled · [L5](#l5) · 2026-10-05, DL-534 item 7 (you OR the orchestrator above sets the level); point 5 still needs you

**Identities and recipients**

[I1](#i1) — people and agents stored as two lists; each write keeps id + name; the built-in name 'developer' goes
> 

[I2](#i2) — 1b + 2a (Rec): a terminal agent gets its id (UUID) when it first connects to Hylla; a restart keeps it; each workflow step keeps its own id, as today
> **UUIDv7, same id on restart** ruled · [I2](#i2) · 2026-10-05, DL-535 item 1 (each restart logged); when a terminal agent's id is minted (1a or 1b) is still open

[I3](#i3) — a1 + b1 (Rec): default name from a pattern, e.g. 'hylla-work.ka-orch-1' (a branch's "/" becomes ".", DL-620); the name is free again when the session ends
> 

[I4](#i4) — **Answered (DL-636/637/643)** · structured recipients only; stable ids; ended recipient history retained; recovery and escalation follow declared permissions. Ships with projects and levels, own level and below from day one; no flat interim release
> Dependent work stays blocked until declared resolution, across restart; no universal Done/archive release and no automatic delivery to a new holder of the name.

[I5](#i5) — a (Rec): run the small channel test (spike) first; it needs you only if it fails · b: design a different route now
> 

[I6](#i6) — a (Rec), adapted: Send previews every selected recipient and project; live choices follow declared reach. Cross-project picker layout remains open; no body-text bypass.
> 

[I7](#i7) — a (Rec): the app makes a lock for each Hylla terminal (mint); an agent outside Hylla is matched to exactly one project by its folder
> 

[I8](#i8) — **Needs you** · a (Rec): retire the shared author word 'orchestrator', so each orchestrator asks under its own id and name; a new ruling replaces DL-413 item 3 · or b: keep it
> 

**Board**

[B1](#b1) — **Needs you** · one board file per project; supersede DL-348 item 18
> 

[B2](#b2) — b: one board on main; each card names its branch, and every board read filters by it
> 

[B3](#b3) — BLOCKED BY (a wait), four rules: loops: a1 (Rec) refuse, or a2 allow · a wait on another board: b1 (Rec) through an anchor, or b2 a direct link · a capacity group: c1 (Rec) a parent card, c2 a label, or c3 no group · who may shift a wait: d1 only you, d2 (Rec) you or a workflow step you declared, or d3 anyone who can see the card (crossing boards and the gate are ruled)
> 

[B4](#b4) — **Needs you** · b: board links get their own stored label; targets must exist; may DEPENDS ON link to code functions from Wave 2 once the F7 test passes: 2-yes (Rec) or 2-no?
> 

[B5](#b5) — a: rename DEPENDS ON, and store the new word too (the word itself: Naming)
> 

[Naming](#naming) — **Needs you** · which word: relies on (Rec), uses, draws on, or another from the list?
> 

[B6](#b6) — **Needs you, Q1 only:** a (Rec) separate DEPENDS ON, plans and made, or b one link with roles? Q2 ruled DL-644/650/655: picker writes structured `links` and `refers_to` edges; text never parsed back; card edits update edges atomically
> 

[B7](#b7) — b (Rec): global default kinds, a project may override via `.hylla/`; alert heading text per kind. Default kinds: 2a (Rec) question, note, command, attention, work, decision, finding · 2b the same plus notice · 2c your own list?
> **Tillsyn defaults, discussed, customised per project** ruled · [B7](#b7) · 2026-10-05, DL-534 item 6; open: the status word ("Needs you" or "Waiting on you") and the Q:/N:/C: title prefixes

[B8](#b8) — a2 several structured recipients · b2 unsent text never enters the board file · c1 an answer closes a question
> **Only explicit recipients, never body-text routing** (DL-636); Respond / Respond all stay; open: how a comment that answers closes its question

[B9](#b9) — **Answered** · live shared typing; stale edits refused with text kept; offline Send queues for reconnect (DL-635).
> **Live shared typing; stale edits refused, text kept** · [B9](#b9) · DL-635

[B10](#b10) — **Needs you** · the agreed card rules; can a parent finish while a child is open: 1a (Rec) no, a BLOCKED BY wait on each child, or 1b yes, 'child of' only groups cards? Deleting a card another project waits on: 2a (Rec) refuse, or 2b allow and flag the far card?
> 

[B11](#b11) — a (Rec): one project at a time, path line, branch chips, sub-project rows · b: object and describe your layout
> **board redesign** ruled · [B11](#b11) · 2026-10-05, DL-531 (Waiting on you the first column; columns reorder and hide; Trello-like phone and iPad) and DL-534 item 4; since then DL-616 item 1 and DL-619 items 2-3 (order by last update, activity tops a card, pinning = top only); path line, branch chips and sub-project rows still open

[B12](#b12) — **Needs you** · a: the build plan (a code · board switch on the graph page; links open their code; one agent call to the code). Exception 1: e1a agents may take two steps for a uuid-only link, or e1b (Rec) they keep one step? Exception 2, only if the F7 test fails: e2a (Rec) links reach the file until D3, or e2b no links to code until then?
> 

[B13](#b13) — **Needs you** · 1a every new ruling also gets a decision card, the chain a live query from it (Rec), or 1b none? Does DL-336 item 5 cover the decisions log: 2a no, it stays one file, or 2b yes, entries become decision cards (No Rec)?
> 

[B14](#b14) — Ruled (DL-623 item 4): a failed embed fails loudly; a search falls back to keyword plus what did embed, and warns. Ruled (DL-625 item 4): a declared, loud limited ingest, labelled
> **off by default, offered in the tutorial** ruled · [B14](#b14) · 2026-10-05, DL-531 item 6; **fail loud, search falls back and warns, never refuses** ruled 2026-10-12, DL-623 item 4; **a declared, loud limited ingest, labelled; amends DL-161** ruled 2026-10-12, DL-625 item 4

[B15](#b15) — a (Rec): one search engine for every graph; keyword first, then meaning; never mix raw scores across files · b: object and describe what you want
> **one search call, any mix of filters, keyword only while embeddings are off** ruled · [B15](#b15) · 2026-10-05, DL-531 item 5; since then DL-560 (one shared ranking, instant filter plus deeper matches)

[B16](#b16) — move to project: create there, then archive here, crash-safe
> 

[B17](#b17) — a (Rec): record that DL-336 item 5 replaces the fold clause; delete the unused fold code (`Board::fold`) · b: keep both. The orchestrator may rule this
> 

[B18](#b18) — **Discuss first** · a card linked to a GitHub issue: MVP or after (q1)? How Hylla reaches GitHub (q2), which key (q3), what crosses (q4), what closes the card (q5), who wins a clash (q6), new issues as cards (q7)? Debated Rec: q1b + q2d + q3b + q4a + q5a + q6c + q7a. Answer any you like; "ok" accepts the Rec
> 

[B19](#b19) — markup flow still needs proof. Ruled DL-662/664: Hylla's phone viewer opens every card file, swipes through files, and back from the first returns to the card; zoom pans first. Mark up opens Apple's tools on a copy; DL-585 item 8 applies only inside markup
> 

[B20](#b20) — DL-633 and DL-634: watch cards, columns or the board; default only Waiting on you, excluding routine status. Walk through keeping or customizing defaults, declared entry types, sender filters, device preferences, snooze, manual Watch and optional auto-watch. User settings change only after approved prompts. Phone previews show title, author and first line only through the end-to-end encrypted path; fixed words remain until it lands.
> 

[B21](#b21) — communication cards vs execution cards (DL-584): how do Hylla's defaults, docs and tutorial offer the split to users?
> 

[B22](#b22) — a "Waiting for agent" column: an answered card moves there by itself and goes to the right agent?
> 

[B23](#b23) — **Ruled requirements: DL-642, DL-665.** Cards/comments nest; questions are marked comments closed by replies. Children appear inside parents with status counts; separate board cards are optional. Parent moves never move children. Narrower rules win loudly; agents only tighten, user-approved loosening is allowed. FE/MCP attach-detach preserve identity. Still open separately: Lift-above versus Lift-own; Flex-fields versus Indexed. Requirements are not shipped evidence.
> 

**Audit**

[U1](#u1) — **Needs you** · run and session nodes + raw call rows; append-only; no findings; or every row a node?
> 

[U2](#u2) — **Answered 2026-10-30** · audit log per project, built with workflows (ruled). Users choose database shards and separate stores; content links across stores without copying; cross-corpus concept connections work across shards, locally and in the organization design.
> 

[U3](#u3) — **Needs you** · the engine stops judging now; 1a ship one example judging definition (Rec), or 1b none? New INV-209 and INV-215 wording: 2a keep 'fails closed' (Rec), or 2b 'reported but does not stop the run'?
> 

[U4](#u4) — event log into audit in the workflow redesign
> 

[U5](#u5) — a (Rec): old tool-call rows are deleted; the run stays; a link says "pruned on <date>" · b: never delete a run something links to
> 

[U6](#u6) — **Needs you** · interactive agents logged as live runs
> 

[U7](#u7) — **Needs you** · question 1, how workflows search the log (built with the audit log in Wave 7): 1a fields only, 1b (Rec) fields plus keywords, or 1c fields, keywords and meaning? Question 2, may a workflow search other projects' logs: 2a only its own, or 2b others too (No Rec)?
> 

**Keys, egress and capture (valv)**

[K1](#k1) — Answered on card 03fc4e1a: c, all of valv is MVP and Hylla's MVP waits on it (DL-621 item 1). RM34 answered on card 003ef3d1: 6a binding MVP (ruled, DL-624 item 3); only 6b, short-lived minted keys, later (also P11 question 1)
> **all of valv is MVP; Hylla waits on it** ruled · [K1](#k1) · 2026-10-12, DL-621 item 1; **MVP for the product; our dev keeps today's setup until valv ships; key mappings in valv; short-lived keys later** ruled · 2026-10-12, DL-624 items 3, 7, 8; **RM34 binding MVP (6a): "each project, level, space, or agent, or applet, gets its own set of keys … pointers to the global valv"** ruled · 2026-10-12, DL-624 item 3 (your answer 5, card 003ef3d1)

[K2](#k2) — Answered on card 40b98c4e: a, a vault with a release channel
> **a vault with a release channel; not a router; not LLM infrastructure** ruled · [K2](#k2) · 2026-10-12, DL-622 item 1, DL-621 item 2; **the only key holder; export errors and warns, you decide; "Valv (Vault)" in settings** ruled · 2026-10-12, DL-624 item 2

[K3](#k3) — Answered on card b9800e33: a, a crate inside Hylla's process
> **a crate in Hylla's process, never a separate process** ruled · [K3](#k3) · 2026-10-12, DL-622 item 2; **own repo only to share it; a separate process only on post-MVP evidence** ruled · DL-624 item 1; **passphrase until Hylla is signed, then Touch ID and Face ID** ruled · card 003ef3d1 item 1, DL-626 item 2; **a reveal takes biometrics, no typed "sudo" key; MVP supports biometric devices only; AI control of the computer is a known weakness in the docs, CONTRIBUTING asks for hardening help** ruled · 2026-10-12, DL-626 item 2

[K4](#k4) — Answered on card 003ef3d1 item 4: b, only valv holds keys; a held key reaches only the outgoing call
> **only valv holds keys; agents see names and descriptions only; DL-206 item 4 stands until valv ships, then only for keys valv does not hold** ruled · [K4](#k4) · 2026-10-12, DL-624 items 2, 3, 8

[K5](#k5) — Answered on card 003ef3d1 items 9 and 10: 1d; plus 2b (Rec): Hylla's own model calls scanned too. Built-in rules add-only goes to the valv talk
> **redact known keys and personal data, send, warn loudly; look-alikes fail loud (test fakes excluded); configurable; in valv's docs** ruled · [K5](#k5) · 2026-10-12, DL-624 item 5

[K6](#k6) — c (Rec): read both formats, plus OpenAI Responses for the ChatGPT route (DL-623 item 2); keep a copy of each answer, streams included; a secret in an answer is converted before the agent sees it (round 2)
> 

[K7](#k7) — Answered on card e5735f9e: a, valv catches each call and strips; Hylla stores it, one record per call; Hylla's watcher counts
> **valv captures each model call, Hylla stores it, one record per call in its audit** ruled · [K7](#k7) · 2026-10-12, DL-626 item 3

[K8](#k8) — Answered on cards fcdd8c97 and 003ef3d1: d, valv's sandbox stops reading held secrets and system-harming actions; not a network gate. The reveal answered on card e5735f9e: Touch ID or Face ID. Walkthrough: a local CA for non-model HTTPS, against P13's "no CA intercept"
> **terminals sandboxed by default** ruled · [K8](#k8) · 2026-10-12, DL-621 item 4; **not a network or tool gate; the sandbox stops reading held secrets; strict by default, configurable; Remote Control off on your machine** ruled · 2026-10-12, DL-624 items 4, 6, 9; **the sandbox also stops system-harming tool calls** ruled · 2026-10-12, DL-624 item 4; **a reveal takes Touch ID or Face ID in Hylla's window, no typed key** ruled · 2026-10-12, DL-626 item 2
> **Not chosen (DL-624):** "MVP egress = model route only" · "deny server-side tools" · "agent network = model API only"

[K9](#k9) — a (Rec): Hylla passes project, branch and agent id at spawn; levels are a declared chain the orchestrator rules, holding key mappings per project, level, space, agent or applet (DL-624 item 3)
> 

[K10](#k10) — a (Rec): the OrcaRouter guide's tests (a)-(e) and steps 5, 6, 8 and 9, with (b), (c) and step 6 rewritten for DL-624, plus Hylla's own, on the real binary
> 

[K11](#k11) — Answered on card e5735f9e: c and more, the phone does every vault action with Face ID plus your Hylla identity
> **the phone can do everything valv allows on the Mac, a new key after a leak included, with Face ID plus your Hylla identity; securing the phone is yours; DL-349 item 4 covers the hidden API-key chat only** ruled · [K11](#k11) · 2026-10-12, DL-626 item 1

**Terminal**

[T1](#t1) — **Ruled (DL-645/653/656/659–661):** daemon list/close for all devices and MCP, no device owner; control survives reconnect, closed stays closed, unclosed tabs never vanish silently, no follow mode. Open: safe discovery under lagom and folder learning
> 

[T2](#t2) — **Needs you** · a (Rec): measure; then one ring in the daemon, size you set, any cut said on screen; this is a new Rust lane (one of two, DL-431) · b: keep three rings, raise the phone's size · c: only say the cut on screen
> **b** ruled · [T2](#t2) · 2026-10-05, DL-524 (2 MiB now, interim); full phone history is audit card 60578539 question 1, not here
→ ruled, not built: full history ruled on 60578539, `alacritty_terminal` in the sessions daemon (DL-534 item 3); the stopgap is deleted in that lane (DL-535 item 9). Ruled DL-573 item 1: the cover bar never hides history rows

[T3](#t3) — **Needs you** · a (Rec): measure wrapping with real Claude Code, keep 'size moves when the phone types' (keeps DL-361) · b: the phone takes the size on open (a new ruling against DL-361) · c: document Claude Code's full-screen mode
> 

[T4](#t4) — **Needs you** · a: the agent's name instead (new DL) · b (Rec): both, e.g. 'main · claude — orch-main-1' · c: the agent's name on the board only?
> 

[T5](#t5) — **Needs you** · a: the folder it opened in decides, the active project only as fallback (Rec), b: the project active when it opened, or c: its current folder; `cd` does not move it under a or b
> 

[T6](#t6) — **Needs you** · 1a land the paste fix, then add the clipboard plugin to the phone; does that need your approval under DL-382: 2a yes (Rec) or 2b no?
> **1a + 2a** ruled · [T6](#t6) · 2026-10-04, DL-522 (plugin approved for the phone; no test touches your real clipboard)
→ partly done: long-press paste landed; the Paste KEY is not proven fixed on device (card 89ee857a)

[T7](#t7) — question 1: 1a (Rec) one run record, owned by audit, a card links to it · 1b keep both run records. Question 2: 2a (Rec) a terminal is not a node; the agent is an identity · 2b each session an agent node on the board
> 

[T8](#t8) — a (Rec): keep your NOTIFY answer (Hylla tells you, never stops the command), built by extending the long-command notice, plus a "quiet is normal" mark · b: the same, no mark · c: a separate new notice
> 

[T9](#t9) — a (Rec): agents refused the Mac's protected folders by default, from the app's existing list · b: no rule
> **an editable default for Downloads, Documents and Desktop** ruled · [T9](#t9) · 2026-10-05, DL-535 items 3 and 6 (system agent: fresh per request, approvals listed with Remove, plain code)

[T10](#t10) — **Needs you** · the image you pasted with Cmd+V: had you copied it as a file in Finder (a), as a picture or screenshot (b), or you don't remember (c)? The three small fixes (Keys panel in place, one keyboard tracker, measure speed first) go ahead unless you object
> 
→ overtaken: the image question is answered by investigation (card 32d38bf8); the drop catch is built (DL-542); Photos and Safari drops: card aa0e64c8. Open: Mac key labels (card 28bf1880 item 1)

[T11](#t11) — every process Hylla starts is controllable, and ending one asks you? Rec: decide with valv's research in hand (DL-553)
> 

[T12](#t12) — what terminal history Hylla keeps, and whether it should? Rec: decide items 1–4 for terminals in the prototype talk; item 5 maybe after release
> 

**Applets**

[A1](#a1) — **Ruled (DL-665 item 4):** running applet separate from source project, explicitly linked; running or attaching it grants no source access. Editing needs declared authority for that project and branch. Source-project tag and runtime storage remain planning choices
> 

[A2](#a2) — **Needs you** · part 1: 1b (Rec) own data plus pinned host queries (or 1a, 1d; raw corpus replication and offline retained-result scope unresolved)? Part 2, what "in full" includes: 2a examples and templates only, or 2b also owed pieces (name which)? No Rec on part 2
> 

[A3](#a3) — **Needs you** · applet data outside DL-466?
> 

[A4](#a4) — a (Rec): owner split for offline applet data, named in the manifest · b: live only (conflicts with offline applets) · c: last writer wins · d: each applet declares its merge rule. Retain selected data; changes only; background sync off by default, optional where supported; raw corpus replication unresolved
> 

[A5](#a5) — a (Rec): accept all five parts (settings, one way to run, close the any-file hole, share by git with the trust prompt, no gallery) · b, c or d: change one part
> 

[A6](#a6) — a (Rec): park for the applet session, device probe first · b: decide some now (name the numbered lines)
> 

[A7](#a7) — AI from applets: one agent API, a tool builder, read-aloud, and Hylla's own mods: what shape, and what is MVP? Plan it with the prototype; no Rec yet
> 

**Sharing, search, navigation**

[S1](#s1) — per device; never moves itself; `Mac: ● bage [Go]`
> 

[S2](#s2) — a (Rec): the host holds open files, grouped by project; typist control proposed · b: last keystroke wins · c: a true merge (new dependency). Retention follows user choices; files opt-in; source replication and offline development edits unresolved. Live shared typing stays
> 

[S3](#s3) — c (Rec): remove mark-all-read on open now; board items as nodes; count terminal notices, then pick a (every bell entry a node) or b (terminal notices stay on the Mac)
> 
→ partly done: comment notices and escalation built (DL-546 item 5); notices kept with no hidden limit and Clear all (DL-614). Opening the bell still marks every notice read

[S4](#s4) — a (Rec): a tap switches that device to the item's project and opens it; one Back returns · b: open without switching · c: ask first · d: only terminals and projects switch
> 

[S5](#s5) — Cmd+F one box; Files first
> 

[S6](#s6) — **Needs you** · a (Rec): search the explorer's folder, never HOME, with a scope line and Widen (or b the terminal's folder, c the project root only)? Is DL-462's bracket a ruling, and may Widen reach all your projects: w-yes (Rec) or w-no?
> 

[S7](#s7) — a (Rec): a palette slot stored with the project, drawn by your theme · b: each device picks the colour · c: a raw colour on the project
> 

[S8](#s8) — one nav store per device
> 

[S9](#s9) — a (Rec): devices share now; people only by git + `.hylla/`; no applet sharing in MVP · b: also in-app sharing with people · c: also in-app applet sharing. Discuss user-owned remote development hosts separately from board relay and hosted corpus services; Hylla never provisions execution hosts (DL-635).
> 

**Code quality**

[Q1](#q1) — look first, with a check
> **a** chosen · [Q1](#q1) · 2026-10-04, on board card Q35 (A-yes)

[Q2](#q2) — only what the push would copy goes first; extend `hylla-sqlite`
> **b** chosen · [Q2](#q2) · 2026-10-04, on board card Q35 (B-narrow)

[Q3](#q3) — a (Rec): the six front-end clean-ups in their own lanes · b: inside the board lane
> 
→ update: card ce93e88d (research team 4) lists what is fixed and what is open, with D1-D4 for you

[Q4](#q4) — a (Rec): import the code review's findings as cards that plan the files, once cards can link to files · b: wait for the duplicate finder
> 

[Q5](#q5) — provision; absent = FAIL
> 

**Tooling**

[D1](#d1) — **Needs you** · launchd job `io.hylla.dailywatch` for the 07:00 watch only; the nightly check is a GitHub workflow
> **A, a scheduled GitHub workflow** ruled · [D1](#d1) · 2026-10-05, card 924816fc (no DL yet; nothing installed on the Mac; replaces the launchd Rec)

[D2](#d2) — a (Rec): take a named security patch at once, phone notice after · b: wait for your OK
> **a** ruled · [D2](#d2) · 2026-10-05, DL-534 item 9

[D3](#d3) — a (Rec): yes to all six doc-comment rules; bage release, then one full re-ingest · b: name the rules you reject
> **a** ruled · [D3](#d3) · 2026-10-05, DL-535 item 5 (rules 2-6; rule 1 was DL-423)

**Visual**

[V1](#v1) — a (Rec): a roundness variable now (you pick from screenshots), a setting next · b: keep the pills · c: a variable only
> **no pills, moderate corners, in rem** ruled · [V1](#v1) · 2026-10-06, DL-545, DL-550, DL-551; corner size: confirm 0.625rem in the walkthrough

[V2](#v2) — a (Rec): name every text size, then cut to about six with screenshots · b: name only · c: cut only
> **a** ruled · [V2](#v2) · 2026-10-05, DL-534 item 5; in rem (DL-550)

[V3](#v3) — a (Rec): status colours as theme variables, with defaults and a contrast test · b: every theme must define them · c: leave them fixed
> 

[V4](#v4) — Ruled: in a narrow window the right sidebar folds first; the left is navigation
> **the right sidebar folds first; the left is navigation** ruled · [V4](#v4) · 2026-10-12, DL-625 item 3

**Other**

[O1](#o1) — board Q8 cont.: all (Rec): accept the six Recs, 1 no · 2 only if E1 fails · 3 yes · 4 later · 5 later · 6 yes; or name the other answer to one question: 1-yes, 2-yes, 3-no, 4-now, 5-now, 6-later
> **all** ruled · [O1](#o1) · 2026-10-05, DL-534 item 8

[O2](#o2) — board Q29: side panel, run-time workflows, fusion judge all AFTER
> **settle in the walkthrough** ruled · [O2](#o2) · 2026-10-05, DL-535 item 8

[O3](#o3) — a (Rec): two release-blocking demo cards: a vulnerability found via the dependency graph; a new math-paper connection · b: they stop blocking release
> **a** ruled · [O3](#o3) · 2026-10-05, DL-535 item 2

[O4](#o4) — formatters as declared rows, later; fix the edition now from the crate's own edition
> **the 8 formatters stay for now; decided before release** ruled · [O4](#o4) · 2026-10-05, DL-535 item 4 (differs from the Rec); the rustfmt edition bug is still open

[O5](#o5) — close board Q14
> 

[O6](#o6) — **Needs you** · C6: channel only (c6a, Rec), or keep long-poll as a backup (c6b)? C7 is overtaken (DL-549, DL-588 item 2); the memory files were deleted (DL-535 item 7)
> **delete done; C7 overtaken by Apple push** ruled · [O6](#o6) · 2026-10-05, DL-535 item 7 and DL-549; C6 (channel only) still needs you

**Anything else**

> 

---

## Prototype use

Written by the plan view: each option switched, and when, newest last. It shows which options mattered.

- **2026-10-04 13:05** · **Chain counts blocked-by** (`chain-blocked_by`): off to on

- **2026-10-04 13:05** · **Chain counts contains** (`chain-contains`): off to on

- **2026-10-04 13:05** · **Chain counts changes** (`chain-changes`): off to on

- **2026-10-05 00:38** · **Layout** (`layout`): Flow to Knowledge graph

- **2026-10-07 18:36** · **Layout** (`layout`): Knowledge graph to Flow · in focus: [F1](#f1)

- **2026-10-07 18:36** · **Layout** (`layout`): Flow to Knowledge graph

- **2026-10-07 18:38** · **Layout** (`layout`): Knowledge graph to Flow

- **2026-10-16 21:55** · **Layout** (`layout`): Flow to Knowledge graph

---

## General thoughts

Written from the plan view's bottom bar, newest last.

- **2026-10-04 13:43:** Test connection.
- **2026-10-09 (from the board):** **Times on everything.**
  - Ruled DL-595: every versioned row (node, edge, embedding, card, comment) is dated by its snapshot window, with no time column per row (item 1); one RFC 3339 UTC format (item 2); backups (item 3); a card Info fold (item 5).
  - Cards and comments show a short time ("14:05", "Yesterday 14:05", "2 days ago 09:30").
  - A 24/12-hour setting, **24-hour by default**. Screenshots go to the developer for approval.
  - A Details expansion on a card shows its metadata (times, author, ids).
  - **To decide in the session:** whether and how times show in the graph view.
- **2026-10-09 (from the board):** **Navigation rule.** "‹" always goes back to wherever you came from. The **board icon** in the bottom bar always goes to the **board home of the level you're in**. Until project and branch levels are planned, that is the one board home. When levels land, each level (project space, branch) has its own board home, and the icon goes there. To plan with the levels (P section) and the prototype.
- **2026-10-09 (from the board):** **A "graph" of settings.**
  - Related settings link to each other: every font setting connects to the others, and the same goes for other groups. From one setting you click straight through to its connected ones, and the page changes to show each.
  - Settings becomes idiot-proof and fast: no scrolling to hunt the one thing that is off, and a way to *learn* what can be set and how.
  - Plus a settings search that works well: keyword may be enough; settings could ship pre-embedded.
  - Rests on DL-592: one global value changes everything, with per-surface overrides.
  - Ruled since: DL-598 (one global base size, a shared type scale); DL-599 (any surface may take its own size); DL-608 item 1 (a setting sits next to the thing it sets); DL-609 (each component scales its own way; the bold step is a General setting).
  - To discuss and plan in the prototype session.
