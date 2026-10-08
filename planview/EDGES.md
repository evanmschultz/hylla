# EDGES — how PLANNING.md carries the graph

The prototype reads `main/PLANNING.md` as its database (DL-468 item 6).
`edges.py` in this folder is the one parser. The server imports it; nothing else parses the file.

Check it: `python3 -B edges.py <path to PLANNING.md>`. It prints counts, then `RESULT: PASS` or every problem.

## Nodes

- A node is an anchor line `<a id="ID"></a>`, followed (after blank lines) by a heading.
- `## ` heading → a **group**. `### ` heading → a **decision**.
- **Read-first pages** (kind `context`): `whole-picture`, `four-four`, and the look-ups `map`, `build-order`, `already-decided`. Context, never a choice: no option cards. Their links are mentions, never edges.
- Groups (sections) in the tree: `naming`, and the 13 sections `sec-f`, `sec-p`, `sec-l`, `sec-i`, `sec-b`, `sec-u`, `sec-t`, `sec-a`, `sec-s`, `sec-q`, `sec-d`, `sec-v`, `sec-o`.
- The 13 `sec-*` anchors are new; nothing else in the file was renamed.
- Not in the tree: `your-answers`. It answers decisions. Its links are checked but are not edges.
- A plain `## ` heading with no anchor ends the node before it.
- The sections the view writes at the end (`## General thoughts`, `## Prototype use`, `## Build into Hylla`) are such plain headings: not nodes. Their `#` links are checked like any other.

## Plain-language lines (DL-471)

`brief()` in `edges.py` reads these; they are never edges. Each counts once, at its first appearance.
- `- **In short:**`, `- **Words used:**` (`- *term*: one line`), `- **Your answer so far:**`, `- **Missing to decide:**`, and the Rec's `- *Why:*`.
- Each option's `*Means:*`, `*Costs:*`, `*Opens or blocks:*`:
  - nested under its option (`- **a** …`, or an italic header line `- *Probe now (Rec):*`), or
  - naming it: `*Means (a, YOUR ANSWER):*`, `*Costs (c, Rec):*`, `*Costs (rec):*`.
  - A shortened label (`*Costs (size on open):*`) goes with the option the run's `*Means (…):*` named.
- A read-first page's numbered items carry their own lines; the box lists them.
- `- **Unblocks:**` (sub-bullets allowed): what answering the decision lets start, in plain words. Written on every chain head and every lone decision. The server sends it as `unblocks`; the chain's header and the box's "Answering this unblocks" show it. Never an edge: write work in words, not `#` links.

## Edge kinds

### 1. contains (derived from the file's layout, not written)

- `whole-picture` is the root.
- `four-four`, `map`, `build-order` and `already-decided` sit under `whole-picture`.
- Every group (`sec-*`, `naming`) sits under `four-four`: the reading path is whole picture → 4/4 → sections.
- Each decision sits under the `sec-*` group above it.

### 2. Shapes (written)

One line under each decision, as its last bullet:

```
- **Shapes:** [B12](#b12), [B13](#b13)
- **Shapes:** none
```

- Under `whole-picture`, `four-four` and `naming` it is a paragraph, without the `- `.
- Rule: a line that, after an optional `- `, starts with `**Shapes:**`. Targets = every `[text](#id)` on it. `none` = no targets.
- Meaning: the node holding the line is UP; each target is DOWN. The target's answer depends on this one (DL-468 item 4).
- On screen: left goes up, right goes down.
- Every decision has exactly one Shapes line. The checker refuses 0 or 2.

### 3. changes (written)

At the end of an option's own line:

```
  - **a** An edge row ... silently. → changes [F3](#f3), [F5](#f5)
```

Or, where the options sit on one line, a sub-bullet under it:

```
- **Options:** **a** follow the path id · **b** pin the version · **c** ...
  - **b** → changes [B16](#b16)
```

- Rule: a line ending in `→ changes ` plus one or more `[text](#id)` links, comma-separated.
- The option is the first `**bold**` text on that line (`a`, `b1`, or a phrase such as `no board access outside Hylla`).
- Meaning: picking that option would change the target decision.
- These may point up as well as down, so they are not checked for cycles.

### 4. Blocked by (written; none in the file yet)

One optional line under a node:

```
- **Blocked by:** [T1](#t1), [B13](#b13)
```

- Rule: a line that, after an optional `- `, starts with `**Blocked by:**`. Targets = every `[text](#id)` on it. At least one link.
- Meaning: a WAIT, "this cannot happen until X is done" (DL-469 item 1). Not a dependency, not up or down.
- It never sets a level or column and is never part of the chain (DL-469 item 2). The view draws it dotted amber.
- Its links are not counted as mentions. A target that is not a tree node, or the node itself, fails the check.

### 5. mentions (derived, optional)

- Every other `[text](#id)` link inside a node's block, to another tree node, not on a Shapes or changes line.
- Counted once per pair. The server may draw them faint, or not at all.

### 6. Touches plan (written; crosses files)

```
- **Touches plan:** [Q1](PLANNING.md#q1), [Q2](PLANNING.md#q2)
```

- The only edge between two md files. `[text](FILE.md#id)`: FILE sits beside this md.
- Meaning: this node asks the same question as that node in the other file. Answer once.
- `edges.py` reads FILE and refuses a link to an anchor it does not hold, or to a file that is not there.
- Never a column, never part of the chain. The view draws it only in "Both", in teal.
- A file with no `four-four` hangs its sections straight off its `whole-picture`. `how-to-use` is a look-up, like `map`.

## Counts (measured on the edited file)

| what | count |
| --- | --- |
| nodes | 112 |
| groups | 16 |
| decisions | 96 |
| contains | 111 |
| Shapes edges | 139 |
| — from `whole-picture` | 14 |
| — from `four-four` | 9 |
| — between decisions, from the Map's "Answer first" column, turned around | 90 |
| — between decisions, from the text of a decision | 26 |
| changes lines | 21 |
| changes edges | 45 |
| mentions (distinct pairs) | 83 |
| decisions that shape nothing | 56 |
| `#` links checked, all resolve | 687 |
| anchors | 116 |
| Shapes cycles | 0 |

## Where the Shapes edges come from

- **The Map.** Its "Answer first" column says which decisions to settle first. If F1 lists F2, then F2 shapes F1. All 90 are in.
- **The whole picture.** Its "Open" lines link the decisions that settle them. The picture is the idea above them.
- **The 4/4.** Its "Proposed" and "proposed only" lines link the decisions that settle them.
- **The text.** 26 edges where one decision's own words lean on another:

| edge | the words |
| --- | --- |
| F1 → F3 | F3's states and DL-217 cascade sit "on the anchor" |
| F1 → B3 | B3 item 2: across projects "the edge goes to an anchor" |
| F1 → T7 | T7: "a card links to its audit run by one edge to an anchor" |
| F2 → P5 | P5: "A resource not yet ingested: F2 c or d" |
| F2 → B2 | B2: `WORK_BRANCH` "into the store registry (F2)" |
| F2 → B4 | B4 item 2: "through F2's registry" |
| F2 → B6 | B6: a `hylla://` mention typed in Markdown "(F2)" |
| F3 → B12 | B12 item 2: anchors "with their state (F3)" |
| F3 → B16 | B16: "Old links follow (F3)" |
| F3 → U1 | U1 item 6: "an audit edge pins the version it saw (F3)" |
| F4 → F2 | F2 b: "version UUID after F4" |
| F7 → B12 | B12 item 5: "after the F7 probe" |
| P2 → U2 | U2: "A project already links artifacts and resources (P2, P5)" |
| P5 → U2 | same line |
| I1 → T7 | T7: "the agent is an identity (I1)" |
| B1 → B3 | B3 item 2: "Across projects (B1: separate files)" |
| B1 → B10 | B10: "With B1 and cross-project blockers" |
| B4 → B12 | B12 item 5: code links "after the F7 probe (B4)" |
| B5 → Naming | B5's options are the Naming section |
| B6 → B13 | B13 item 3 walks "DEPENDS ON and plans targets" |
| B6 → Q4 | Q4: finding cards that "plan (B6)" the files |
| A1 → P8 | P8: "yes to c, because an applet is a project (A1)" |
| Q1 → T8 | T8: "not a second copy (Q1)" |
| Q1 → T9 | T9: "One list, not two (Q1)" |
| Q2 → B14 | B14: "One runtime, not a third"; Q2 Rec: "one embedding runtime" |
| D3 → F7 | F7: "run it again with D3"; D3: "re-run the F7 probe" |

## Edges I am unsure of (added)

- **F4 → F2.** Only timing: F2's pin gains a version UUID once F4 lands. F4 → F3 is in the Map for the same words, so I kept it consistent.
- **Q2 → B14.** B14's "one runtime" line is Q2's item. It could instead be a plain mention.
- **D3 → F7.** Each cites the other. I put D3 up because the D3 change is what the second F7 probe tests.
- **F3 → B16.** Each cites the other. I put F3 up because B16 says its links follow F3.
- **B5 → Naming.** Naming is B5's detail, not a separate decision. Naming is a group under the 4/4 because it is a top-level `##` in the file.
- **I1 → T7.** Already reached through I1 → I2 → T7.
- **whole-picture → 14 decisions, four-four → 9.** Read as "the idea is up" (DL-468 item 4). Someone could read "this decision settles that line" the other way.
- **four-four under whole-picture.** The brief lists them in that order. They could be siblings.
- **B1 → L4** (from the Map). L4's own text does not say why B1 must be answered first.

**changes edges I am unsure of:**
- **F1 a → 9 decisions.** These are the decisions whose Rec relies on the anchor that F1 b makes. F2 is left out: its address question stands with or without an anchor.
- **F6 b → B3, F5, B13.** From F6's "The gate, the walker and the chain need each verb to mean one thing". I read the gate as B3, the walker as F5 and the chain as B13.
- **B8 a2 → I6.** I6's Send button names one target.
- **S1 b → S4.** S4 switches "that device"; a shared project would switch both.
- **L1 a → L4; L1 b → L2, L4, L5.** L4 says it reopens if L1's order is rejected. Under b, a level is a card subtree, so L2's branches and L5's folder level change too.
- **I1 b → T4.** T4's agent name "lives in the agents table".
- **F3 b → B16.** If links pin, B16's "Old links follow" no longer holds.

## Considered and left out

- **F1 → F2, as changes.** F1 says that if the last-seen title is refused, "F2's never a raw address line goes". That is a Needs-you line, not an option. As a Shapes edge it would make a cycle with F2 → F1.
- **F5 → B12.** F5 says "far hop with the board graph view (B12)". That is timing, and it would make a cycle with B12's Map entry.
- **B16 → F3** (cycle with F3 → B16). **B5 → P5** (P5 cites B5 for the name only).
- **D3 → B4.** Only in the branch where the F7 probe fails.
- **I8 b → I4.** A shared author against a channel per agent: plausible, but the file never links them.
- **B10's parent-finish question → B3.** It is a Needs-you, not an option.
- **U2 b → P2, P5.** The text says a is safe because of them, not that b changes them.
- **P1 a → L3, I7, B1** ("no Rust reader"). Plausible, but the file never says it.
- **F4 options → F2, F3.** Both already say "after F4", whichever option wins.
- **No changes edge found** for: P3, P4 b, P5 b, P7 b, L2 b, L4 b, B2 a, B4 a, B7 a, B9 a, B14 b, S3 a, T1 b/c, Q1 b/c, U2 b, U7, O4, D1. Their options touch only their own decision, as far as the file says.
- **Build order "needs" lists.** Waves are not decisions, so they are not edges.

## Not checked

- Whether the developer reads "Shapes" the way DL-468 item 4 says. That wording is his to approve (DL-468 item 4, last bullet).
- DL-468 is on branch `work/dl456` only. It is not in this lane's decisions log.
