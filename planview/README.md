# Plan view — PLANNING.md as a graph

A prototype (DL-468 item 6). Not part of Hylla. No Rust, no SQLite.
`PLANNING.md` is the database: the page reads it on every request and writes your answers into it.

## Run it (two commands)

```
pnpm --dir planview/web install --offline && pnpm --dir planview/web build
python3 -B planview/server.py --md /path/to/PLANNING.md --port 8765
```

Open http://127.0.0.1:8765. The server listens on 127.0.0.1 only.
To try writes safely, point `--md` at a copy. `--dist <dir>` serves another build (for testing a build beside a live server).

**Two md files, two graphs:** give `--md` once per file. `Label=PATH` names it on the page; a bare path is named after its file.

```
python3 -B planview/server.py --md Plan=/path/to/PLANNING.md "--md=Other file=/path/to/OTHER.md" --port 8765
```

- The header switch shows one file, or **Both**.
- In Both, each file is laid out on its own, in its own frame. The only lines between frames are **teal**: a `**Touches plan:** [B4](PLANNING.md#b4)` line in one file, pointing at a node in the other.
  - A teal line never crosses a box. It runs in the gaps between levels and between the files, in a lane of its own. Lines from one node share their lanes (one bundle that branches); lines from two nodes never lie on top of each other.
- `Fit chain` frames the clicked chain; with nothing clicked it is `Fit start` (the read-first pages and sections of the first file). Names stay readable (zoom 0.55 at least); a chain too long for that starts at its head, the rest a pan away.
- `Whole file` shows everything: every file's frame, whole, however small that makes it.
- Click a node: its teal lines light, and the nodes at their far end are outlined in teal. Its box lists them under "Where it touches another file". From one file alone, such a link switches to Both and goes there.
- Every write (comment, choice, thought, use log, "This should be in Hylla") goes into the md the node belongs to. A thought with nothing selected goes into the file shown, or the first file in Both; the bar says which.
- `edges.py` checks each Touches plan link against the file beside it. Tests: `python3 -B planview/test_server.py --fresh <new scratch folder>` copies the live PLANNING.md there, plus any file its Touches lines name (read only), and tests the copy. The two-file tests run only when a second md copy is given: `test_server.py <plan copy> <second md copy>`, side by side in one folder, with a copy of every other file the second md's Touches lines name (its check fails without them).

**From your phone, on the same Wi-Fi:** add `--lan`.
- The server also listens on the Mac's LAN address.
- It prints ONE line with both URLs and a random token: this Mac's, then the phone's. Open the Mac one.
- On the Mac, the page shows **Open on phone** at the top right. It opens a small panel with the phone link: select it, send it to your phone (AirDrop or Messages), open it there.
  - Only the page on the Mac gets that link (a request from 127.0.0.1). A request over the LAN never does.
  - The token is in no other log line (requests log it as `<token>`) and never in the md.
- Every request without that token gets 403, on both addresses. The first page sets a cookie, so the page's own requests carry it.
- A new token each start. Anyone on the network with the link can read and write the md: stop the server when done.
- Without `--lan` nothing changes: 127.0.0.1 only, no token, no phone panel.

**From your phone, anywhere, over Tailscale:** add `--tailnet` (or `--bind <tailnet address>`).
- The server listens on 127.0.0.1 and the Mac's Tailscale address only. `--tailnet` reads it from `tailscale ip -4` (or a `utun` interface); it changes no setting.
- `--bind` takes 127.0.0.1 or an address in `100.64.0.0/10`. It refuses `0.0.0.0`, IPv6 and any Wi-Fi or LAN address, before anything listens. `--lan` cannot be combined with either.
- Every request over the tailnet needs the token, as with `--lan`. A request from 127.0.0.1 needs none: the Mac's browser opens the plain URL.
- **Open on phone** gives the tailnet link, and the graph prototype's link when there is one.
- Anyone on your tailnet with a link can read and write the md: stop the server when done.

**From your phone, over Tailscale, with `tailscale serve` in front:** add `--behind-tailscale-serve` (and `--serve-port <N>` when serve is not on 443).
- The server listens on 127.0.0.1 only. `tailscale serve --bg --https=<N> http://127.0.0.1:<port>` forwards the tailnet's HTTPS to it, so no other address listens and the firewall is not asked.
- Serve's requests arrive from 127.0.0.1. So in this mode EVERY request needs the token, the Mac's own too: open the "this Mac" URL the server prints.
- The Host check also accepts this Mac's MagicDNS name (read from `tailscale status --json`, `Self.DNSName`), with `:<N>` unless serve is on 443. No other mode accepts it.
- **Open on phone** gives `https://<machine>.<tailnet>.ts.net[:N]/?token=…` and the graph link.
- In every mode, a request carrying a forwarding header (`Tailscale-User-*`, `X-Forwarded-*`, `Forwarded`, `X-Real-IP`) counts as remote: it needs the token, and it never gets the phone links.
- It cannot be combined with `--lan`, `--tailnet` or `--bind`.

**The graph prototype, on the same server:** add `--graph-dist <dir>`, a vite build of the app's graphproto page made with `--base /graph/`.
- It is served at `/graph/`, behind the same token. Only its page and the files beside it are served; the app's other pages need the desktop app.
- Its data is baked in when it is built: rebuild it to see a newer plan. The server reads the build from disk on every request, so no restart is needed.
- Tests: `PLANVIEW_REAL_TAILNET=1 python3 -B planview/test_server.py --fresh <dir>` also runs the bind test over the real Tailscale address. It is opt-in because listening there can raise the macOS firewall's "accept incoming connections?" dialog.

Checks:
- `python3 -B planview/edges.py <md>` — the graph checker (step 1).
- `python3 -B planview/test_server.py <a COPY of the md>` — the write tests. It refuses the live file.

## What each thing does

**Options panel** (top of the right column; `Options` on a phone). Each option is one thing Hylla's graph views may need. Every switch is logged in the md (below). The choice is remembered in this browser.
- **Layout:** Flow or Knowledge graph.
- **Flow direction:** Left to right (the default, on every screen, phone too) or Top to bottom. One tap; remembered. The arrow keys follow it.
- **Highlight depth:** 1 step, 2 steps, or the whole chain. The lit chain, the pin filter and the counts all follow it.
- **The chain counts:** contains, shapes, changes, blocked by. Each in its stored direction (the node holding the line is up).
  - Default: shapes only, among decisions only. A chain is what really depends on a decision, up and down.
  - Sections and context items (the whole picture, the 4/4) are hubs: every decision hangs off one. Counting `contains` walks through them, and then one click lights most of the plan.
  - Saved chain kinds without the decisions-only mark are not trusted: they go back to the default.
  - Columns never change: they always use contains and shapes only (DL-469 item 2).
  - Counting `changes` draws those edges dash-dot. The ← → keys always follow the columns.
- **Sections:** group by section (Flow: each section's decisions sit together in a column, in a band with the section's letter; Knowledge graph: a pull towards the section). Collapse a section to one node: its decisions fold into it, and their edges move onto it. A moved edge that would run both up and down is left out and counted under the list.
- **Names shown:** all, or focus and chain only (with nothing clicked: section names only). The knowledge graph never draws two names on top of each other, so some chain names can be left out where they would overlap.
- **Show decisions:** all, unanswered only, answered only (answered = a line under it in YOUR ANSWERS). Sections always show.
- **Into Hylla** on each row: "This should be in Hylla" for that option (below).

**Theme** (top right): Hylla's default, Catppuccin: Mocha (dark, the default), Latte (light), or System (follows the Mac live). The choice is saved in this browser.

**Chains, apart**: a chain is decisions joined by Shapes. Unrelated chains sit apart, with empty space between them, in both layouts.
- The read-first pages and the sections come first. Each chain follows in a block of its own; lone decisions sit last, in a grid.
- Each chain has a header: each head (a decision nothing in the chain shapes) and "→ unblocks: …", from its `**Unblocks:**` line. A lone decision's header is its own Unblocks line.
- No line runs from a read-first page or a section to a decision (it would cross other boxes). Click the page or section: what it holds and shapes lights up instead.
- No line crosses a box. Shapes inside a chain run through gaps of their own; a wait, an option's effect (`changes`) and a preview run along the gaps between levels and cross on a corridor no box stands in. Checked on the page: every drawn line against every box, both files, both directions, = 0.
- Knowledge graph: each chain pulls to a place of its own, each file to its own side.

**Layouts**:
- **Flow** — runs left to right on every screen unless Options → Flow direction turns it. The start of the flow is up.
  - Left to right on every screen, with the switch, is DL-472 (board card `ab6b8f47`); it supersedes DL-470 item 1 (flow along the longer side).
  - **Read first** pages (the whole picture, the 4/4, and the look-ups Map, Build order, Already decided) have a double outline and their place in the name: `1 ·`, `2 ·`, `Look-up ·`. They are context, never a choice.
  - The reading path, whole picture → 4/4 → each section, is one thick line.
  Scroll pans. Pinch or Ctrl+scroll zooms. Drag pans. `+`, `−`, `Fit` sit in their own strip under the drawing, so they never cover a node.
  - Zoomed out, names stay at least 11px on screen and are cut shorter ("P1 · Whe…"), down to zoom 0.34; below that (near `Whole file` only) they shrink.
  - `−` stops at the `Whole file` picture and is dimmed there; `+` stops at 2× and is dimmed there. A dimmed zoom button keeps keyboard focus.
  - Left to right, the start view ends between two levels, not across a box, when that keeps names readable (zoom 0.55 or more); otherwise the cut stays, a hint that more lies to the right.
  - A chain header wider than the view ends in "…" at the view's edge, never cut through a letter; pan to read the rest.
  - A long edge runs through a gap of its own in each column it crosses, so it never cuts across a box.
    Long edges from one node share one line until they branch off.
  - Sections stay in file order where that adds no crossings.
- **Knowledge graph** — Hylla's cosmos.gl force layout. Scroll zooms, drag pans. It comes to rest within 2 s (measured 2.4 s from reload on a 390×844 page). `+`, `−`, `Fit chain` (when a node is clicked) and `Whole graph` sit in a strip under it.
  - A chain member whose full name would overlap another is named by its id ("B12").
  - With both files: a teal ring marks every node with a link to the other file. Click one: its links are drawn, routed round every dot and the clicked name (a grid search), sharing a trunk. A name a line must cross is hidden while the line shows. A link with no free path at this zoom is not drawn, and a note says how many. A link to a node off screen runs to the edge and names it there ("← 37 links").

**Nothing happens on hover** (DL-469). No box, no highlight, no movement. Only the cursor shows a node can be clicked.

**First click** on a node: an info box, in the order you decide (DL-471): title · In short · Words used · the options as cards · Recommended, with its Why · Your answer so far · Missing to decide · waits · Full text (folded) · comments. A read-first page lists its items instead of options.
- **Option cards**: each shows its letter and one short line. Point at a card, Tab to it, or tap it (phone): what it means, costs, and opens or blocks, in a popover beside it (under it on a phone). The pointer can move onto the popover; Esc closes it. This is the only hover: graph nodes still do nothing.
- On a wide screen the box docks to the right edge. The view moves so the node and its immediate neighbours sit in the part the box leaves free, zooming out to 0.8 at most; when they cannot all fit there, the node is centred.
- When docking would leave under 280 px of graph beside the box (a window from about 700 to 955 px wide), the box is a sheet at the bottom instead, as on a phone, and the node sits above it.
- Its chain, up and down, is lit. Everything else is dimmed: the boxes fade, the names turn grey and stay readable.
- **Waits:** "Waits on" (its blocked-by targets) and "Waited on by", as buttons. The side list says the same for the focus, and a screen reader hears "Waits on 2. 1 waits on it." Shown only when the file has waits.
- `This should be in Hylla`: an optional note, then `Write it`. Only `Cancel` throws the note away: `Esc` in the note does nothing, as in the comment box.
- Only edges on a path through the clicked node are lit. An edge that skips past it stays dim.
- A long box scrolls inside itself. Another node's box opens at its title, whatever the last one was scrolled to. When a resize turns the docked box into a sheet, or back, the field you are typing in stays in view; with none, it opens at its title.
- `Open full text` in the box shows the whole section from the md. On a pinned node it opens beside the pinned box, and the pin stays.
  - Move to another node (a click, `Jump to`, an arrow) and the full text follows you to it. Jump out of a pinned chain and the pin and the full text beside it both close; the new node's box opens.
- Click empty space: clears it. A screen reader hears "Nothing selected.", as with `Esc`.
- **Unsent words stay with their node.** A comment (and its picture) or a "This should be in Hylla" note typed and not sent is kept for that node: open another node and its box is empty; come back and the words are there. A resize, a pin, an unpin or `Fold the box` keeps them too. They live in the page only: a reload of the page loses them.
  - Words typed while a comment or a note is being written stay in the box, unsent: only what went out leaves it.
  - An Options row's `Into Hylla` note is kept the same way when the side list folds away or a phone's `Options` closes.
- A resize keeps your place: the box stays docked inside the graph, and when the width changes (a window dragged, a phone turned) the clicked node and its neighbours are framed again in the part the box (or a phone's sheet) leaves free. With nothing clicked, the start picture (the one on load, or the last `Fit start`) is framed again for the new shape; after a pan or zoom, the same middle stays in the middle. A zoom out made at a small size is brought back to the `Whole file` picture at a larger one. A change of height alone (a notice, a phone keyboard) moves nothing.
- A write (comment, choice, thought) leaves the view where it is, pinned or not; only a change in which boxes show (a pin, a filter, a collapse) frames it again. Switching the layout to Flow frames the clicked node and its neighbours, or the start with nothing clicked.
- While a write runs, its buttons are dimmed but keep keyboard focus (`aria-disabled`); a second click or `Enter` does nothing. So does `Add comment` with nothing typed.

**Second click** on the same node: **pin**. (Also: the `Pin` button, `Enter` on the graph, or `P`.)
- The box moves to a panel at the top. `Fold the box` shrinks it to one line, for more graph.
- The graph shows only that node's chain, framed to fill the view, in both layouts. A change of width frames it again.
- Click another node in the chain: it is pinned instead.
- `Esc` steps back: list → preview → full text → unpin → deselect. It works with focus anywhere but a text field: on the graph, a button, an Options radio or checkbox, or the `Jump to` list.

**Loading mark**: if a click's work takes time, a small ring sits by the pointer until the new picture is ready. No delay is added anywhere.

**Use log and "This should be in Hylla"** (what to build into Hylla): see "What the server writes" below.

**Phone width** (700 px and less):
- Tap = first click. Tap again = pin. One finger pans, two fingers pinch.
- The box is a sheet at the bottom, above the zoom strip (so Fit stays in reach); it scrolls inside itself. The tapped node is kept above it.
- The options and the side list fold into the `Options` button. `Esc` or its `Close` closes it, and focus goes back to `Options`.
- Knowledge-graph names near the screen edge move inward, so none is cut off.
- The bottom bar follows the visible screen, so it stays above the keyboard.

**Up and Down buttons** in every box (`← Up: n next`, `Down: n next →`): the same as the arrow keys, for a phone or a pointer. They count the NEXT step of the lit chain; the line above them ("Whole chain: 5 up · 3 down") counts the whole chain, so a button never shows more than the chain. Several ways: the same chooser opens; tap one. Each button's spoken name starts with its visible words.

**Needs you**: the badge shows on an open call only you make: marked so in YOUR ANSWERS or by its own `**Needs you:**` line, and not answered yet. The header counts them ("37 need you"), the same count the md gives. A Rec that only says "Needs you if it fails" marks nothing.

**Screenshots**: paste a picture into the thought bar or a comment box, or use its `Picture` button. It is held until you add the text; then the server saves it beside the md under `.hylla/evidence/planview-images/` and the text gets `![Screenshot](…)`. A comment's picture shows in the box.
- Only png, jpg, gif and webp, checked by their bytes, not their name. Anything else is refused, with nothing saved.
- At most 10 MB; a bigger one is refused, naming its size and the limit.

**Answering this unblocks** in every decision's box: its Unblocks line, then each box it shapes, by title, as a button.

**Pictures**: a link to a `.png`, `.jpg`, `.gif` or `.webp` beside the md (`[Picture](.hylla/evidence/…/x.png)`) is a button; it shows the picture large over the page (Esc or Close). `![alt](x.png)` shows it small in the box. The server serves only raster pictures from the md's own folder (`/api/file`); a path that leaves the folder, a symlink out, an SVG or any other file is refused.

**Arrows** (focus the graph first: click a node, or Tab to it). They follow the flow (DL-470 item 3):
- Left to right: `←` up, `→` down. Top to bottom: `↑` up, `↓` down. Always one step along the lit chain (from a read-first page or a section: what it holds and shapes).
- One neighbour: you move to it. Several: a list opens. `↑` `↓` or the mouse; `Enter` or click picks. `Esc` closes.
- Nothing selected: `→` starts at the root.

**Options** in the box:
- Click an option card: PREVIEW. The decisions it changes get a dashed purple outline and a "changed by" tag. A legend says which.
  - The view frames them in the part the box and legend leave free: the box docks to the right edge (the bottom on a phone) and never covers a marked node. Names may get small to fit them all.
- `Choose`: writes the choice into YOUR ANSWERS.
- `Accept the Rec`: writes "ok" there.
- The comment field under the box: writes a comment under that node.

**Bottom bar**: a general thought, added under `## General thoughts` at the end of the file.

**Blocked by** (a wait, DL-469): a `- **Blocked by:** [X](#x)` line under a node. Drawn dotted amber, apart from the chain. It never sets a column and is never lit as part of the chain. The live md has none yet.

**Counts**: "N up · M down" for the focus, in the header, the box and the side list.

**Reload note**: the page checks the file every 2 s. If it changed on disk, a note offers Reload. A reload, from either Reload button, also clears a refused write's "changed on disk" alert, since it asked for that reload.

**Side list** (right): "Jump to" any node; the options; the chain as a list of buttons, by distance, and its waits; the colour key; the keys.

## What the server writes

All writes: the page sends the file hash it loaded. A changed file is refused (409), nothing written.
A write that would make the checker fail is refused (422), with the problems. Then a temp file, `fsync`, rename.

- Comment: `> **Evan, <date time>:** <text>` after the node's last line, before the next anchor.
- Choice: `> **b** chosen · [F3](#f3) · <date time>` on the node's YOUR ANSWERS line. A later one is added, never overwrites.
- Thought: `- **<date time>:** <text>` under `## General thoughts`, made once at the end.
- Option switched: `- **<date time>** · **Highlight depth** (`depth`): whole chain to 2 steps · in focus: [F3](#f3)` under `## Prototype use`, made once at the end. A collapse names its section: `(`collapse`, [B · The board](#sec-b)): on`.
  - Only the options and values in `OPTIONS` (server.py) pass; anything else is refused (400). The line holds no free text.
- This should be in Hylla: `- **<date time>** · [B12](#b12) (seen in Flow): <note>` or `- **<date time>** · option **Highlight depth** (`depth`, set to 1 step): <note>` under `## Build into Hylla`, made once at the end. The note is optional.
  - Options have no anchor in the md, so a line names the option by its name and key.
- Picture (`POST /api/picture`): a new file under `.hylla/evidence/planview-images/` beside the md, named by date and time plus a random part, never overwriting. The md itself changes only through the comment or thought that links it.
- The three end sections are plain `##` headings, not nodes. Each entry lands in its own section, whichever was made first.
- Text containing `→ changes`, `**Shapes:**`, `**Blocked by:**` or an anchor is refused: the checker would read it as graph.
- The page sends one write at a time, each with the hash the last returned, so quick switches never refuse each other.

## Copied from app/ (copies, never imports)

| here | from `main/app/` | changed |
| --- | --- | --- |
| `web/src/features/graph/toCosmos.ts` | `src/features/graph/toCosmos.ts` | comments shortened; `hexToRgb` exported |
| `web/src/features/graph/toGraphology.ts` | `src/features/graph/toGraphology.ts` | chunked builder left out |
| `web/src/features/graph/PlanCosmosCanvas.tsx` | `src/features/graph/GraphCanvas.tsx` | adapted: store, fold, search, HUD, DEV seam left out; hover ring and hover callbacks off; chain colouring, arrows, outlines, framing into the uncovered part, a name filter, names kept inside the canvas, section clusters, a zoom strip, short names for crowded chain members, and the routed links between files (`plan/touchRoute.ts`) added; collision padding 12 and a 2 s settle; the theme colour is read from the page, not the canvas host (cosmos.gl writes its own colour into the host, so the copied code never saw a theme change — a candidate fix for app/) |
| `web/src/plan/NodeBox.tsx` | styled after `src/features/graph/NodeDetailPanel.tsx` | new content |
| `web/src/styles/globals.css` | `src/styles/globals.css` | theme, base kept; colour tokens hold Catppuccin Latte/Mocha from `src/modules/theme/themes/catppuccin.ts`; shadcn, tw-animate, code-highlight, terminal and editor rules left out; `--chain`, `--preview` and one focus ring added |
| `web/src/styles/fonts.css` | `src/styles/fonts.css` | none |
| `web/src/components/ui/button.tsx`, `badge.tsx` | `src/components/ui/` | radix `Slot` (`asChild`) left out; button: `inactive` added (`aria-disabled`, keeps focus, its click does nothing) — a candidate fix for app/ |
| `web/src/components/ui/input.tsx`, `textarea.tsx`, `alert.tsx`, `kbd.tsx` | `src/components/ui/` | none (`kbd`: `KbdGroup` left out) |
| `web/src/lib/utils.ts` | `src/lib/utils.ts` | `cn` only |
| `web/src/lib/hylla.ts` | types in `src/lib/hylla` | cut to the fields the copies read |
| `web/index.html` theme script | `graph.html` | storage key `planview-theme` |
| `web/vite.config.ts` gl-bench alias | `vite.config.ts` | none |

Libraries: the exact versions in `app/package.json` (cosmos.gl 3.3.0, graphology 0.26.0, React 19.2.7, Vite 8.0.16,
plugin-react 6.0.2, Tailwind 4.3.1, TypeScript 7.0.2, clsx, tailwind-merge, cva, fontsource, axe-core 4.13.0 for the a11y scan),
plus `graphology-types` 0.24.8, the version app's lock resolves. No library app/ does not use.

New here: `server.py`, `test_server.py`, `web/src/plan/*` (App, chain, chains, flowLayout, FlowCanvas, IntoHylla, Markdown, OptionCard, OptionsPanel, PictureAttach, api, kinds, options, planCosmos, touchRoute).

## Not done

- Sections are not fully in file order: on this md, file order costs 1449 crossings against 1300, and no single swap back towards file order is free.
- A teal line, and a wait or effect line along a gap, passes under a chain's header (drawn over it, so the words stay readable). The live md has no waits: their routing is proven only through the same router as the 40 `changes` lines.
- Top to bottom with Both: the two files sit side by side, so `Whole file` on a phone is a very small overview.
- Knowledge graph: a big chain still sits close; after `Fit chain` a few members of a tight knot stay unnamed (the side list names them all).
- Knowledge graph, both files: at `Whole graph` zoom many links cannot be routed between dots that touch (measured: 76 of 159 not drawn at whole zoom, every one counted in the note); one or two `+` steps draw them.
- The phone keyboard was not seen on a real phone. The bottom bar follows `visualViewport`; a 390×450 window (standing for the keyboard) keeps it on screen.
- The page was not opened on a real phone over the LAN or the tailnet. The tailnet token rule is proven by `test_server.py` with the client address set to a tailnet one; the real-address tier is opt-in.
- The "Open on phone" panel was seen with its `/api/phone` answer stubbed to a fake link. That only the Mac gets the real link, with its token, is proven by `test_server.py` over HTTP, not in a browser.
- A pinned chain of fifty fills the view, but at about 0.45 zoom: ids read, full names need zooming in or the side list.
- A click on a node with many immediate neighbours (P1: 12) cannot fit them all beside the box at 0.8 zoom; then the node is centred and a few sit outside the view.
- Each arrow-key step through an option's choices is one use-log line.
- A screen reader was not run; checked instead with axe-core (WCAG 2.2 AA tags: no violations, light and dark, wide and 390 px) and the keyboard.
- How an option's effects are written in the md (`→ changes`) is a proposal, owed to the developer (DL-468 "Open").
- Top to bottom: each level is one wide row, so the 4/4 and most sections start off screen to the side; pan or `Fit start`.
- An option popover closes when the pointer leaves the card in any direction but towards the popover (no delay is added).
- Option cards and the tall-screen flow were checked headless (Playwright, axe-core, 1440×900 and 390×844), not on a real phone or with a screen reader.
- An editor that saves in the instant between the server's last hash check and its rename can still lose to it.
- Panels have a fixed width: a size you give a panel is not kept, and sidebars do not open at their minimum (DL-606 and DL-615 not shown).
- The text scale predates DL-598 and DL-609: no one base size, no per-component steps, no bold-step setting.
- No gated a11y check: the axe-core scans above were run by hand, and no gate runs them.
- On a phone, the start view shows two whole levels (the whole picture, then the 4/4 and the look-ups), with empty space above and below. Left to right on a tall screen (DL-472) with names kept readable does that; `Top to bottom` or `Whole file` shows more.
- On a phone, a pinned chain is framed whole: B (23 nodes) draws its boxes about 51 px wide, too small to read the names. Zoom in, or read the box's lists.
- A dimmed node keeps its name, ✓, kind stripe and Needs-you dot at full strength; only the box fades. Faded with it, the stripe and dot measured 1.1-1.7:1, under WCAG 1.4.11's 3:1.
- In Latte, three kind colours on the stripe measure under 3:1 against the page: section yellow 1.73, read-first cyan 1.62, answered red 2.73 (Mocha's in use: 3.49 and up). Each kind is also shown another way (double outline, a section's bold name, ✓, the dot's ring in the text colour), so the stripe is never the only cue.
- The knowledge graph's `+` and `−` are never dimmed: this code sets them no floor or ceiling (cosmos.gl's own zoom limits were not checked). Only the flow's stop and dim.
- axe-core could not decide the contrast of some text (it reports it as overlapped by another element); that text was not checked by hand.
- Unsent words are kept in the page, not the browser: a reload or a closed tab loses them, with no warning. Nothing on screen lists the nodes that hold unsent words.
- The knowledge graph does not keep its place on a resize with nothing clicked; only the flow does.
- On a phone, opening the full text of a pinned node scrolls the top panel to it, so `Unpin` and `Hide full text` sit above, a scroll or `Esc` away.
- `Fit start` at 1440×900 cuts three boxes outside the start set (P11, P13, K11) through their names at the graph's right edge. The start view on load does not; `Fit` lines its edge up only with the boxes it frames.
