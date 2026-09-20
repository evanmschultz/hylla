# Two sidebars — the design

Status: proposal. Needs his approval before a builder starts.
Scope: the desktop app shell and the phone that mirrors it.
Ruling this answers: "graph connected and projects being in sidbar and applets and the normal
sidebar being files or source control, and two sidebars and all configurable on which side they go
and which is displayed in what sidebar."

Everything below was run and looked at. Screenshots read, not just taken — listed at the end.

---

## 1. What it looks like when it works

You open Hylla.

Two sidebars. One on each side. The middle is your work.

**Left** is the terminal furniture you already know. Files. Source Control.
**Right** is Hylla. Your projects. The graph. The board.

Each sidebar has a row of buttons along its bottom. That row is its panel list.
Click a name, that panel shows. Click it again, that sidebar folds away.

Drag a button from one row to the other and the panel moves sidebar.
Right-click either sidebar and pick "Move to the other side" and the whole sidebar swaps.

Nothing is lost when both are folded. The middle grows. Two thin edges stay clickable.

```
┌──────────────────────────────────────────────────────────────────┐
│ ▣  ⌘  🔔   Default ›  │ shell │ Graph │ +        Search      ⚙   │
├───────────────┬──────────────────────────────┬───────────────────┤
│               │                              │                   │
│  FILES        │                              │  PROJECTS         │
│               │                              │                   │
│  src/         │                              │  ● hylla    main  │
│    app/       │    terminal · editor         │    14,985 nodes   │
│    modules/   │    graph · board             │                   │
│  docs/        │                              │  ○ my-book  draft │
│  Cargo.toml   │                              │    812 nodes      │
│               │                              │                   │
│               │                              │  [ Add a project ]│
├───────────────┤                              ├───────────────────┤
│ Files │Source │                              │ Projects │ Graph  │
│       │Control│                              │ Board    │        │
└───────────────┴──────────────────────────────┴───────────────────┘
  hylla · main                                    Open AI agent ⌃I
```

The graph is no longer a thing you summon from a menu.
It is a panel with a name, in a sidebar, next to your projects.

The board is no longer invisible. Same.

---

## 2. What exists today, and the gap

I ran it. Live backend on :4952 with 14,985 real nodes. Vite on :1420. 1440x900.

### One sidebar. Always left. Hardcoded.

`app/src/app/WorkspaceLayout.tsx:106-120` — the sidebar panel is written **first** in the
`ResizablePanelGroup`, the workspace second. Order in the JSX **is** the position.
There is no side option. No prop. Nothing to set.

`app/src/app/WorkspaceLayout.tsx:132` — the phone drawer is `side="left"`, a literal.

I searched the whole app tree for `sidebarPosition`, `panelPosition`, `secondary`, `auxiliary`,
`dock`. Zero hits in app code. **A second sidebar does not exist in any form.**

### Two panels. A hand-written if/else.

`app/src/app/App.tsx:1251-1276` is a two-branch ternary:
`explorer` → FileExplorer, anything else → SourceControlPanel.
No registry. No map. No third option possible without editing that ternary.

`app/src/modules/sidebar/types.ts:1` — `SidebarViewId = "explorer" | "source-control"`.
A closed union of two.

`app/src/modules/sidebar/SidebarRail.tsx:22-30` — the two rail buttons, built inline in the
render function.

A third view exists but is not on the rail: **Commit Graph**, reached as a nested row inside
Source Control. I saw it. It is a fourth navigation idea in a surface that already has three.

### The rail is a bottom bar, not a left strip.

`App.tsx:1284-1288` puts `SidebarRail` **after** the panel body in a flex column.
36px tall (`SidebarRail.tsx:6`). Two buttons splitting the full width.
This matters: moving to a left/right icon strip is a visual change, not just a data change.

### Sidebar state is in localStorage. Not in settings.

`app/src/modules/sidebar/useSidebarPanel.ts:14-16`
- `terax.sidebar.view`
- `terax.sidebar.width`
- `terax.sidebar.collapsed`

No settings UI touches any of them. They are per-webview and invisible.

### Where the graph and the board actually live

Two separate HTML entry points: `app/graph.html`, `app/kanban.html`.

The graph has **two** desktop routes that do different things:
- command palette → `openFeatureTab("graph")` → an in-app **tab** (`App.tsx:1115`)
- phone drawer → `openFeature(...)` → a separate **window** (`app/src/modules/tabs/lib/openFeature.ts:23-31`)

The drawer only renders when compact (`App.tsx:1278`), so at desktop width it is absent.

**The board has no desktop route at all.** I typed in the palette and confirmed it: no kanban
command exists. `app/src/modules/command-palette/commands.ts` has no `kanban` entry.

### Git wins the word "graph". I saw this happen.

I typed `graph` into the palette. Two results:

```
Git    Open git graph      <- first, pre-highlighted
View   Open graph          <- Hylla's, second
```

Type "graph", press Enter, you get git's commit graph.
Hylla's own knowledge graph is filed under the category **View** and named just **graph**.

`commands.ts:236` is `git.graph` / "Open git graph".
`commands.ts:291` is `graph.open` / "Open graph".

### The projects list already exists. It is floating on a canvas.

I opened the graph. The **ARTIFACTS** card sits top-left, overlapping the node search box behind
it. It lists `hylla-fixture/hylla-model` (7,826 nodes) and `graph-e2e-growth` (7,159 nodes), each
with `Summarised 0%`, plus a "Whole corpus" button.

That card is a project list. It is in the wrong place and has no home.

Six floating boxes share that canvas: artifacts, node search, stats, colour legend, two layout
buttons, and an ingest bar. The graph itself renders as a blob roughly a quarter the width of the
pane. **The chrome outweighs the thing.**

While the graph tab was open, the left sidebar still showed Source Control and "No repository".
480px of empty panel, beside a squeezed graph. The two know nothing about each other.

### Accessibility, as it stands

From the live accessibility tree:
- The sidebar is one `complementary` landmark with **no accessible name**. Two unnamed
  complementary landmarks would be indistinguishable to a screen reader. A name per sidebar is
  owed the moment there are two.
- The rail is `aria-pressed` buttons, not a `tablist`. It behaves like tabs and does not announce
  as tabs.
- Source Control's header has three icon buttons, two of them disabled ("Fetch from remote",
  "No upstream configured"). Sighted users see three unlabelled icons.

### The gap, in one line

Everything the ruling asks for is missing: the second sidebar, the side choice, the panel
assignment, a home for the graph, a home for the board, and a named place for projects.

---

## 3. Is a "project" the space, the artifact, or a third thing?

**It is a third thing. The tree decides this — it is not his call.**

And it already has a home. Do not build a new table.

### A terminal space is not it

`app/src/modules/spaces/lib/store.ts:5-19`

```ts
export type SpaceMeta = {
  id: string;
  name: string;
  root: string | null;
  env: WorkspaceEnv;
  color?: number;
  createdAt: number;
  updatedAt: number;
};
```

A shell environment, a folder, a colour and a tab list.
Stored in `terax-spaces.json`, a frontend file.
**It knows nothing about Hylla.** No artifact field, no branch, no graph.
And `root` is nullable — a space can have no directory at all.

### A Hylla artifact is not it either

`crates/hylla-model/src/artifact.rs:24-30` — `ArtifactRef { artifact_id, branch }`.
Plus `ArtifactMeta { display_name, latest_version }`.

**There is no filesystem path on an artifact.** Not on the ref, not on the meta.
Ingest takes the path as a passing argument and never stores it.

An ingested paper has no directory. A repo you deleted still has its graph.

### So neither is a superset. A project is the join.

A project is: **a directory you have open, and the graph of it.**

### The join already exists in settings.db

`crates/hylla-settings/src/migrate.rs:216`
```sql
ALTER TABLE trusted_paths ADD COLUMN artifact_id TEXT;
```
`crates/hylla-settings/src/trust.rs:166` — `pub artifact_id: Option<String>`

Bound explicitly by `trust_bind` (`trust.rs:351`), or on first GDD write by TOFU
(`trust_acquire_first_write`, `trust.rs:418`).

**That table is `canonical absolute path → artifact_id`.** Durable, in the right database,
already written by the product.

**Decision: the Projects panel reads `trusted_paths`.** A project is a trusted root bound to an
artifact. A space can then point at a project instead of carrying its own idea of one.
Building a second path-to-artifact map beside this one would be a duplicate source of truth.

### One sub-question, which I am ruling rather than sending to him

`trust.rs:336` states, verbatim: *"Branch is deliberately absent: the binding key is `artifact_id`
alone"*. But `ArtifactRef` makes branch mandatory, and a branch is a line of development
(DL-257, DL-258).

So: is one project one `artifact_id`, or one `(artifact_id, branch)` pair?

**One `artifact_id`. Branch is a selector inside the project, not part of its identity.**

Why: a GDD workspace is a new branch of the artifact (DL-322). If a branch were a project, every
GDD session would mint a project and the list would fill with temporary copies. That settles it.

The Projects panel shows the project name, with the current branch as a line under it.

### One defect worth naming now

`app/src/features/graph/GraphPage.tsx:66` sets `artifact_id` to `basename(path)`, with
`branch: "main"` and `version: "0.0.0"` also hardcoded. Two repos both named `main` collide.
That guess is exactly what a real project record replaces.

---

## 4. What an applet is

**His word. He has not defined it. This section is his to confirm.**

I did the work first. Here is the inventory and the readings.

### Everything Hylla owns that is not files and not source control

| Surface | Lives today | How you reach it |
|---|---|---|
| Graph canvas | own window `graph.html` | palette only, named "graph" |
| Board / kanban | own window `kanban.html` | **nothing** |
| Artifact picker | inside the graph window | no route of its own |
| Node search | inside the graph window | no route of its own |
| Node detail | inside the graph window | no route of its own |
| Ingest launcher | inside the graph window | no route of its own |
| Workflow event feed | inside the kanban window | no route of its own |
| Pairing (phone) | `features/pairing/PairingPanel.tsx` | settings |
| Models / Harness / Prompts / Agents | settings window | settings |

### Three readings that fit

**A — an applet is a Hylla panel.**
A named thing with a home in a sidebar slot, exactly like Files and Source Control.
Fits his sentence most literally: he lists projects, graph and applets as peers of files and
source control, then says which sidebar shows what.
Cheapest. Explains "which is displayed in what sidebar" word for word.

**B — an applet is a small widget, several visible at once.**
Supported by the tree: the graph window already holds four widgets with no life of their own.
Implies a widget registry plus a layout engine, not a panel list. Much bigger.

**C — an applet is a user-declared surface.**
A definition a user ships, like a workflow definition. No recompile to add one.
Lines up with HYLLA.md §1: our defaults ship as user-editable definitions.

### Recommendation

**A, built with C's shape. B is a different question and should not be answered inside this work.**

Concretely: an applet is a **panel**, and the panel list is a **registry**, not a compiled union.
Our own panels are the seed rows. Later a declared panel joins the same registry with no
recompile. A and C are the same design at two ages.

B changes the layout model. Settle it separately, after he has used A.

**Ask him: is an applet a panel (A), or a widget you place several of (B)?**

---

## 5. The configuration

Four things are configurable. Nothing else.

1. **Which side each sidebar sits on.** Left or right. They swap together — never both on one side.
2. **Which panels live in which sidebar.** Any panel, either sidebar.
3. **Which panel is showing** in each sidebar. Already how it works.
4. **Width**, per sidebar. Already how it works, for one.

### Both collapsed

The middle takes the whole window.
A thin edge stays on each side — the same edge the resize handle already uses.
Click the edge, that sidebar comes back showing its last panel.
The header's existing "Toggle sidebar" button toggles the **left** one; a second button toggles
the right. Both keep working with both collapsed.

### Default for a new install

```
LEFT   Files · Source Control          showing Files
RIGHT  Projects · Graph · Board        showing Projects
```

Left open. Right open. Same widths as the single sidebar has today.

Why Projects and not Graph as the right default: on a first run there is no graph to show.
There is a "no projects yet" state with one button, and that button is the honest first action.

### Migration from today

`terax.sidebar.view` / `.width` / `.collapsed` carry over to the LEFT sidebar. Nothing is lost.

### How the settings screen stays short

**The primary route is not a settings screen. It is the sidebar itself.**

- Drag a rail button from one rail to the other. The panel moves.
- Right-click a sidebar → one item: "Move to the other side".

That is the whole feature, done where you are looking at it.

**Settings gets one small section called "Sidebars", and it is a picture, not a list.**

```
  Sidebars

  ┌─────────┐              ┌─────────┐
  │  LEFT   │              │  RIGHT  │
  ├─────────┤              ├─────────┤
  │ Files   │              │ Projects│
  │ Source  │              │ Graph   │
  │ Control │              │ Board   │
  └─────────┘              └─────────┘

           [ Swap sides ]

           [ Reset to default ]
```

Two lists you can drag between. Two buttons. No toggles at all.
A dyslexic reader sees the shape of the answer before reading a word.

**Banned in this section:** a checkbox per panel, a dropdown per panel, a "position" select.
Those are the wall of toggles the rule is about.

### Where the preference is stored

`app/src/modules/settings/store.ts` — the `Preferences` type (:114), defaults at :284,
persisted to `terax-settings.json` (:200, :344).

Why there and not localStorage: it is the only store with a settings UI, and the only one a user
can see and change. Moving the three existing `terax.sidebar.*` keys in with it puts all sidebar
state in one place.

Shape:

```ts
type SidebarLayout = {
  /** Which sidebar sits on the left. The other is on the right. */
  primarySide: "left" | "right";
  /** Panel ids, in rail order. An unknown id is dropped, never fatal. */
  groups: { primary: string[]; secondary: string[] };
  /** Showing panel per sidebar; null means folded. */
  active: { primary: string | null; secondary: string | null };
};
```

An id in the preference that the registry does not know is **dropped with a console warning**,
not a crash. That is what lets a declared panel disappear when its declaration does.

---

## 6. The units

Ordered. The graph and the board get a home in **U2**, before any configuration exists.

Each unit names ONE observable that proves it done.

---

**U0 — name Hylla's graph so it wins its own word.**
Rename the palette entry: "Open graph" → **"Open knowledge graph"**, category View → **Hylla**.
Add a kanban entry: **"Open board"**, category Hylla.
Files: `app/src/modules/command-palette/commands.ts`.
**Observable:** typing `graph` in the palette puts "Open knowledge graph" first, above git's.
Risk: low. Independent of everything else — ship it first, on its own.

---

**U1 — panel registry replaces the ternary.**
`SidebarViewId` becomes an open `string` id.
One registry: `{ id, label, icon, render, badge? }`.
`App.tsx:1251-1276`'s ternary and `SidebarRail.tsx:22-30`'s inline array both read the registry.
Files: `app/src/modules/sidebar/*`, `app/src/app/App.tsx`.
**Observable:** a third panel added to the registry alone appears on the rail and renders, with
zero edits to `App.tsx` or `SidebarRail.tsx`.
Risk: low. Behaviour-preserving refactor with the same two panels.

---

**U2 — the second sidebar, and the graph and board get a home. RISKY.**
Add a second `ResizablePanel` after the workspace in `WorkspaceLayout.tsx`.
Position is FIXED right in this unit. No preference yet.
Register three Hylla panels in the right sidebar: **Projects, Graph, Board**.
Graph panel embeds the existing `GraphPage`. Board panel embeds `KanbanPage`.
Both windows stay; the panel becomes the default home and the window becomes "pop out".
Delete the compact-only `PhoneDrawerSection` FEATURES array — the registry replaces it.
Files: `app/src/app/WorkspaceLayout.tsx`, `app/src/app/App.tsx`, `app/src/modules/sidebar/*`.
**Observable:** from a cold start at 1440x900, with no palette and no menu, the board renders in
the right sidebar in one click — and the terminal in the middle does not remount.
Risk: **RISKY.** `WorkspaceLayout.tsx:91-94` records that the panel group stays mounted so
rotating across the breakpoint never remounts terminals or editors. A second panel must not break
that. The falsifier is: keep a PTY running, fold and unfold both sidebars, cross the 768px
breakpoint twice, and assert the same PTY id.

---

**U3 — the Projects panel.**
Reads `trusted_paths` through fe-api. One row per project: name, branch, node count.
Empty state: one line and one button, "Add a project".
Selecting a project sets the scope every other Hylla panel reads.
Files: `app/src/features/projects/*`, `crates/hylla-fe-api/*`.
**Observable:** two trusted roots bound to different artifacts render as two rows; clicking the
second changes the artifact the Graph panel draws.
Risk: medium. New fe-api surface. Needs its own Tauri-leg check (`app/src-tauri`).

---

**U4 — the graph's floating boxes come off the canvas.**
The ARTIFACTS card is deleted — the Projects panel is its replacement.
Node search becomes a panel. Stats and legend become one collapsible strip along the canvas edge.
Ingest moves into the Projects panel's "Add a project".
Files: `app/src/features/graph/GraphPage.tsx`, `ArtifactPane.tsx`, `SearchPane.tsx`.
**Observable:** at 1280x800 the graph canvas has at most one overlay visible, and no two overlays
overlap each other. Screenshot read, not just captured.
Risk: medium. `GraphPage.tsx:314-316` records that the node detail panel overlays deliberately —
a width-consuming dock caused a live problem (DL-29 FC2). **Keep node detail as an overlay.**
That caution is about the graph's inner panel, not about the app-shell sidebar.

---

**U5 — the configuration.**
`SidebarLayout` in `Preferences`. Migration from `terax.sidebar.*`.
Drag a rail button between rails. Right-click → "Move to the other side".
Both-collapsed edges.
Files: `app/src/modules/settings/store.ts`, `app/src/modules/sidebar/*`, `WorkspaceLayout.tsx`.
**Observable:** move Graph to the left sidebar, swap sides, quit, relaunch — Graph is still in the
sidebar on the right-hand-turned-left position, and an unknown id in the stored preference is
dropped with a warning instead of a blank screen.
Risk: **RISKY.** Persistence plus migration plus layout. Two oracles hide here; split if the
builder reports it.

---

**U6 — the Sidebars settings section.**
The two-column picture above. Drag between. Swap. Reset.
Files: `app/src/settings/sections/SidebarsSection.tsx`.
**Observable:** the section renders no checkbox and no dropdown, and a change made there is
visible in the app without a restart.
Risk: low.

---

**U7 — the phone.**
See §7. Depends on U2.
**Observable:** on the phone the one drawer shows both groups with their headings, and the panel
set matches the desktop's registry with no second hardcoded list anywhere.
Risk: medium. Needs a real device or simulator run, and he has asked to be asked before any
device capture.

---

**U8 — accessibility, owed by U2 and not deferrable past it.**
Each sidebar gets a named `complementary` landmark ("Workspace", "Hylla").
Each rail becomes a real `tablist` with roving tabindex and arrow-key movement.
The three icon buttons in Source Control get visible labels or a visible tooltip.
**Observable:** an automated axe run over the two-sidebar shell reports zero landmark-name and
zero tab-role violations. **No such automated check exists today** — this unit builds the first one.
Risk: medium, and it is the one HYLLA.md Rule Zero item 2 names as owed.

---

### Order

```
U0  ──────────────────────────────────────────  (independent, ship first)

U1 ──> U2 ──┬──> U3 ──┐
            │         ├──> U5 ──> U6
            ├──> U4 ──┘
            ├──> U7
            └──> U8
```

U0 is independent of all of it.
U3 and U4 are parallel.
U7 and U8 are parallel with U3/U4.
U5 waits for the panels to exist — configuring an empty registry proves nothing.

---

## 7. The phone

**The drawer is right for a phone. Keep it. It is not a second design.**

### What the phone is today

`app/src/mobile/PhoneDesktop.tsx:108-110` imports `@/app/App` and mounts it.
**The phone runs the same App.tsx.** There is one app.

One switch decides layout: `app/src/modules/settings/settingsSheet.ts:31-33`,
`import.meta.env.MODE === "mobile"` — build mode, never width.
Then `WorkspaceLayout.tsx:33-35`: phone build AND under 768px gives compact.
Compact swaps the docked panel for a Sheet drawer (`WorkspaceLayout.tsx:129-141`).

And the phone is currently **ahead of the desktop**. `PhoneDrawerSection.tsx:13-16`:

```ts
const FEATURES = [ {graph, "Graph"}, {kanban, "Kanban"} ]
```

Rendered only when compact (`App.tsx:1278`).
The phone reaches Graph and Board from its drawer. The desktop reaches neither.
**The only Hylla navigation in the sidebar tree today is gated to the phone by one line.**

### How two sidebars and one drawer reconcile

One registry. Two presentations.

| | desktop | phone |
|---|---|---|
| panels | the same registry | the same registry |
| groups | two docked sidebars | two sections in one drawer |
| side choice | left / right | not shown — a drawer has one side |
| which panel shows | per sidebar | the drawer's last pick |

The drawer gets the two groups as two labelled sections, in the order the preference says:

```
  ┌────────────────────┐
  │  WORKSPACE         │
  │   Files            │
  │   Source Control   │
  │                    │
  │  HYLLA             │
  │   Projects         │
  │   Graph            │
  │   Board            │
  │                    │
  │  DESKTOP SESSIONS  │
  │   ...              │
  └────────────────────┘
```

Never two drawers. Never a drawer per side.

`PhoneDrawerSection.tsx`'s hardcoded FEATURES array **is deleted** in U2. It becomes the Hylla
group, read from the registry. That is what stops the phone and the desktop drifting again.

### One thing that does not sync, and that is deliberate

`app/src/mobile/ipc/routes.ts:21-30` lists `store` under `LOCAL_PLUGINS`:
*"Plugins the phone shell registers itself; their state is the phone's, never the desktop's."*

So `terax-settings.json` is per-device. **The layout preference does not cross the link.**

That is the right answer and it should stay: a phone and a desktop want different widths and a
different fold state. What mirrors is the **registry** — which panels exist, what they are called,
which group each belongs to. What is per-device is the **presentation** — side, width, fold.

If he wants the assignment itself to sync, that is a separate ruling and a separate unit.

---

## 8. What I could not settle

**1. "Applet" — his word, undefined.**
I recommend it means a **panel**, with the panel list being a registry (§4, reading A built with
C's shape). I did not guess it into the units: U1 builds a registry either way, and B would change
only what a registry entry renders.

> **Question for him:** an applet is a panel you switch to — or a small widget you place several
> of at once?

**2. Whether the Graph and Board keep their separate windows.**
The design keeps both windows and makes the panel the default home. A second monitor is a real
reason to pop the graph out. But two homes for one thing is the exact confusion §2 records.

> **Question for him:** once the graph lives in a sidebar, should "pop out to its own window"
> stay, or go?

**3. Whether a project's name is the folder or the artifact id.**
`trusted_paths` stores the path; the artifact stores a `display_name`. They can disagree.
I did not pick. It is one line in the Projects panel and it can be decided when he sees it.

**4. Why kanban.html fails in a plain browser.**
The page shows *"invoke hylla_kanban_board failed — retrying…"* — a Tauri-arm message — while the
backend answers `GET /kanban_board` with 200 and all eight columns, and the graph page on the same
origin correctly picks the HTTP arm. **I could not derive why it takes the Tauri arm.** It needs
its own investigation, and it is not part of this design.

**5. The phone drawer, not run.**
`/mobile.html` opens on "Pair with Hylla" and needs a real desktop pairing. §7 is code-derived.
A device or simulator run is owed, and he has asked to be asked first.

---

## What I ran, and the screenshots I read

Live: devserver on :4952 (real corpus, 14,985 nodes across two artifacts), Vite on :1420,
Chromium at 1440x900. Browser leg only — the Tauri IPC is not exercised.
Playwright slot: clean, no contention.

- `/Users/evanschultz/Developer/hylla/hylla/main/sbdesign-01-desktop.png`
  Desktop first screen. One sidebar, left, 478px, showing Source Control's "No repository" empty
  state. Rail along the bottom: Files | Source Control. The word Hylla appears nowhere.
- `/Users/evanschultz/Developer/hylla/hylla/main/sbdesign-03-palette-graph.png`
  I typed `graph`. Git's "Open git graph" is first and pre-highlighted; Hylla's "Open graph" is
  second, under "View".
- `/Users/evanschultz/Developer/hylla/hylla/main/sbdesign-04-graph-tab.png`
  Graph tab open. ARTIFACTS card overlapping the node search box. Six floating boxes. The graph
  itself is a small blob. The left sidebar still shows Source Control and "No repository".

Also read, from the earlier passes:
`.playwright-mcp/ac2-desktop-main.png`, `ac2-graph.png`, `ac2-kanban.png`,
`ac2-palette-an.png`, `ac2-palette-graph.png`, `sb-05-graph-open.png`, `sb-08-kanban-standalone.png`.
