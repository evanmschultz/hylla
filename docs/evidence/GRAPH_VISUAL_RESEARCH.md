# Graph visual research — exemplars, techniques, palettes

Access date for every URL below: **2026-09-15**. Every link in this file was fetched and returned
HTTP 200 on that date. Nothing here is recalled from memory; claims carry the quote or the source
that produced them. Where a source did not say what was asked, the section says so rather than
filling the gap.

---

## TOP 3 — start here

| # | Open this | Why it is the pick |
|---|---|---|
| 1 | **Neo4j Bloom scene interactions** — https://neo4j.com/docs/bloom-user-guide/current/bloom-visual-tour/bloom-scene-interactions/ + action list https://neo4j.com/docs/bloom-user-guide/current/bloom-appendix/bloom-appendix/ | The interaction model is written down verbatim and is exactly the one we lack: hover = label, click = select, double-click = inspector, right-click = context menu, `Expand` = "Expands all the neighbours of the selected nodes", `Dismiss other nodes` = "Hides everything that is not selected". Copy this contract. |
| 2 | **Paul Tol's colour schemes** — https://sronpersonalpages.nl/~pault/ (PDF: https://sronpersonalpages.nl/~pault/data/colourschemes.pdf) | Categorical palettes with published hex values that are colour-blind safe AND high-chroma — the "not muted for information display" requirement, solved, with swatches on the page. |
| 3 | **Sigma.js live demo** — https://www.sigmajs.org/demo/index.html (storybook of individual behaviours: https://www.sigmajs.org/storybook/) | A clickable, WebGL, MIT-licensed reference for the exact stack shape we already have: typed node colours, degree-scaled sizes, zoom-dependent labels, hover neighbourhood highlight with the rest dimmed. |

---

## 1. The examples — clickable table

| Name | Link (verified 2026-09-15) | Licence / status | What makes it legible |
|---|---|---|---|
| Neo4j Bloom | https://neo4j.com/product/bloom/ · docs https://neo4j.com/docs/bloom-user-guide/current/bloom-visual-tour/ | Commercial (Neo4j) | Category colour + size assigned per node label in a visible Legend, and every interaction is a named, documented action. |
| Neo4j Browser | https://neo4j.com/docs/browser-manual/current/operations/result-frames/ · styling https://neo4j.com/docs/browser-manual/current/operations/browser-styling/ | Commercial, free to use | Auto-chosen captions on every node plus double-click-to-expand/undo, so the graph grows under your finger instead of arriving as a wall. |
| Dgraph Ratel | https://docs.dgraph.io/ratel/console/ · source https://github.com/hypermodeinc/ratel (Apache-2.0 at https://github.com/dgraph-io/ratel) | Apache-2.0 | Renders a **subset** first and offers "Expand remaining N nodes", which is the anti-hairball default — see the caveat in §4. |
| Cytoscape.js | https://js.cytoscape.org/ · demos https://js.cytoscape.org/demos/tokyo-railways/ and https://js.cytoscape.org/demos/colajs-graph/ | MIT (verified via GitHub API) | Stylesheet-driven: node/edge appearance is declarative CSS-like selectors, so "colour by type" is one rule, not render code. |
| Sigma.js | https://www.sigmajs.org/demo/index.html · https://www.sigmajs.org/storybook/ · docs https://www.sigmajs.org/docs/ | MIT (verified) | WebGL renderer with zoom-dependent label culling and a hover mode that keeps the neighbourhood lit and fades everything else. |
| cosmos.gl (our renderer) | https://cosmos.gl/ · https://github.com/cosmosgl/graph | MIT (verified) | GPU force layout — the reason 10k nodes can move at all; it gives position, not legibility, which is the gap this report addresses. |
| Cosmograph (hosted, built on cosmos.gl) | https://cosmograph.app/run/ | Commercial / free tier | Upload a CSV and get a live large-graph view; the useful part to study is its colour-and-size-by-column controls. |
| Gephi | https://gephi.org/features/ · layout tutorial https://gephi.org/users/tutorial-layouts/ | GPL-3.0 (verified) | Partition-by-attribute colouring and rank-by-degree sizing as first-class UI concepts, not code. |
| Gephi Lite (in browser) | https://gephi.org/gephi-lite/ | Open source, browser build | Same partition/ranking model, clickable now, no install. |
| Graphistry | https://www.graphistry.com/ · live demo https://hub.graphistry.com/graph/graph.html?dataset=Facebook · client https://github.com/graphistry/pygraphistry (BSD-3-Clause) | Commercial; client BSD-3 | GPU server-side rendering of very large graphs with brushable histograms as the filter surface. |
| yFiles demos | https://www.yfiles.com/demos · edge bundling https://www.yfiles.com/demos/layout/edgebundling | Commercial | The widest catalogue of *layout* demos anywhere — hierarchic, radial, organic — side by side on the same data. |
| Linkurious Ogma | https://linkurious.com/ogma/ · https://ogma.linkurious.com/ | Commercial | Investigation-grade: halos, badges, grouped nodes and progressive expansion designed for analysts walking a graph. |
| ReGraph / KeyLines (Cambridge Intelligence) | https://cambridge-intelligence.com/regraph/ · techniques guide https://cambridge-intelligence.com/keylines/graph-visualization-techniques/ | Commercial | The techniques guide is the best plain-language writeup of *why* each visual encoding works. |
| Obsidian graph view | https://obsidian.md/help/plugins/graph | Commercial app, docs public | The closest analogue to our problem, and its whole legibility story is four sliders + colour Groups — see §2. |
| Kumu | https://kumu.io/gallery | Commercial / free public projects | A gallery of *finished, opinionated* graph aesthetics — worth it purely as visual reference. |
| G6 (AntV) | https://g6.antv.antgroup.com/en/examples | MIT (verified) | Hundreds of runnable examples including bundling, combos and hierarchical layouts, each with source. |
| vis-network | https://visjs.github.io/vis-network/examples/ | Apache-2.0 (verified) | Simple, readable arrow/direction rendering and edge-label defaults that read correctly without tuning. |
| Graphia | https://graphia.app/ · https://github.com/graphia-app/graphia | Open source (SPDX not reported by the GitHub API — check the repo's LICENSE) | Desktop, handles very large biological graphs; strong at visual clustering. |
| Memgraph Lab | https://memgraph.com/lab | Commercial / free | A modern graph-DB console; useful as a second data point beside Bloom for "what a DB console looks like in 2026". |
| Arrows.app | https://arrows.app/ | Free web tool (Neo4j Labs) | Not a big-graph renderer — it is the reference for *how a typed graph should look when drawn by hand*. Good source of visual targets. |
| NeoDash | https://neo4j.com/labs/neodash/ | Open source (Neo4j Labs) | Dashboard framing: graph panel next to tables and filters rather than a graph alone. |

> **UNVERIFIED:** Bloom's productisation has moved around inside Neo4j's product line (Aura "Explore").
> I did not verify any successor-product claim, so none is made here. The Bloom docs above are live.

---

## 2. What they do that we don't — techniques, each with a link

### Colour by node TYPE, not one colour for everything
- Gephi calls this **partition** colouring on a categorical attribute, and **ranking** for numeric —
  two different menus, deliberately: https://gephi.org/features/
- Obsidian does it with user-defined **Groups**: "Click the colored circle to give the group a color."
  (https://obsidian.md/help/plugins/graph)
- Cytoscape.js does it as a stylesheet selector rather than render code: https://js.cytoscape.org/
- **For us:** node *type* (planner/droplet/QA/evidence) takes the hue. **State** (blocked/done/failed)
  must NOT take a second hue — see the next two items, or the palette collapses.

### State via a second channel: halo / outline / glow, not hue
- Ogma's analyst view uses halos and badges as an overlay channel distinct from node colour:
  https://linkurious.com/ogma/ · https://ogma.linkurious.com/
- Cambridge Intelligence's guide makes the "don't clutter with repeated text" argument for encoding
  over labelling: "Color coding links makes it easy to pick out clusters of the same color, and you
  don't clutter your chart with repeated text."
  (https://cambridge-intelligence.com/keylines/graph-visualization-techniques/)

### Node sizing by degree / importance
- Cambridge Intelligence, on a centrality view: "The redder nodes are those that are more central,
  or well-connected, to the network."
  (https://cambridge-intelligence.com/keylines/graph-visualization-techniques/)
- Bloom ties text size to node size so a big node stays readable: "The size of the text on nodes is
  dynamic in relation to the size of the node."
  (https://neo4j.com/docs/bloom-user-guide/current/bloom-visual-tour/bloom-scene-interactions/)
- Obsidian exposes it as one slider: "Node size controls the size of the circle representing each note."
  (https://obsidian.md/help/plugins/graph)

### Edge bundling
- Runnable demo: https://www.yfiles.com/demos/layout/edgebundling
- The original technique paper, full PDF, mirrored and reachable:
  https://aviz.fr/wiki/uploads/Teaching2014/bundles_infovis.pdf
- **Caveat for us:** bundling helps when many edges share endpoints/hierarchy. Our `blocks`/`parent`
  edges are sparse and directional; bundling would hide direction. Consider it only for `twin_of`.

### Arrows / direction that read at a glance
- vis-network's example set is the cleanest reference for arrowheads, curvature and self-loops:
  https://visjs.github.io/vis-network/examples/
- Obsidian makes direction opt-in: "Arrows toggles whether to show the direction of each link."
  (https://obsidian.md/help/plugins/graph)

### Labels: hover vs persistent, and at what zoom
- Bloom: "Hover over a node or a relationship to see its label and selected properties."
  (https://neo4j.com/docs/bloom-user-guide/current/bloom-visual-tour/bloom-scene-interactions/)
- Neo4j Browser persists a caption always: "The nodes already have sensible captions assigned by the
  Browser, which auto-selects a property from the property list to use as a caption."
  (https://neo4j.com/docs/browser-manual/current/operations/result-frames/)
- Obsidian fades labels by zoom with a single control: "Text fade threshold controls the text
  transparency for the name of each note." (https://obsidian.md/help/plugins/graph)
- Sigma.js implements zoom-dependent label culling in the renderer: https://www.sigmajs.org/docs/
  (behaviours individually runnable at https://www.sigmajs.org/storybook/)

### Selection = highlight the neighbourhood, dim the rest
- Bloom: "Left-click on a single node or relationship to select or deselect it." Multi-select is
  Cmd/Ctrl. Filtering greys the rest: "all filtered elements are greyed out in the Scene, they are
  still visible but you cannot interact with them."
  (https://neo4j.com/docs/bloom-user-guide/current/bloom-visual-tour/bloom-scene-interactions/)
- Bloom also ships the hard version as a named action — `Dismiss other nodes`: "Hides everything that
  is not selected." (https://neo4j.com/docs/bloom-user-guide/current/bloom-appendix/bloom-appendix/)
- Sigma's demo does the soft version live (hover ⇒ neighbours lit, rest faded):
  https://www.sigmajs.org/demo/index.html

### Multi-hop highlight, not just immediate neighbours
- Obsidian's local graph is depth-parameterised: "Each level of depth will show notes connected to the
  notes revealed at the previous depth." (https://obsidian.md/help/plugins/graph)
- Bloom walks outward by repeated `Expand`: "Expands all the neighbours of the selected nodes"
  (https://neo4j.com/docs/bloom-user-guide/current/bloom-appendix/bloom-appendix/)
- Bloom also has a direct path action: `Path` — "Shows the shortest path between two selected nodes"
  (same page). For us that is `blocked_by` chains, which is the question we actually ask.

### Filtering / faceting UI
- Obsidian's filter set, verbatim: "Search files lets you filter notes based on a search term." ·
  "Tags toggles whether to show tags in the graph." · "Existing files only toggles whether to show
  notes that exists in your vault." · "Orphans toggles whether to show notes without any links."
  (https://obsidian.md/help/plugins/graph) — **"Orphans" is directly our case: hide unblocked leaves.**
- Cambridge Intelligence on time filtering: "The user can scroll and pan to choose an exact window of
  time, and filter the chart to show only relationships that were active during that period."
  (https://cambridge-intelligence.com/keylines/graph-visualization-techniques/)
- Graphistry's brushable histogram panel: https://hub.graphistry.com/graph/graph.html?dataset=Facebook

### Layout choice
- Compare layouts side by side on the same data: https://www.yfiles.com/demos and
  https://g6.antv.antgroup.com/en/examples
- Gephi's own layout tutorial explains when each is appropriate:
  https://gephi.org/users/tutorial-layouts/
- **For us:** `parent` and `blocks` are DAG-shaped. A hierarchical/layered layout reads the dependency
  direction for free; force-directed reads it not at all. That is likely the single biggest reason
  ours "never looked like a graph". yFiles' demo index is the fastest way to see the difference.

### Focus + context, and surviving 10k nodes
- Ratel's approach is render-a-subset-then-offer-more; the docs for the Graph tab are one sentence,
  but the behaviour is discussed here: https://github.com/dgraph-io/ratel/issues/50 and
  https://discuss.hypermode.com/t/force-ratel-to-render-all-nodes/8398
- Cambridge Intelligence's summary: "Take advantage of features in our products such as combinations,
  filtering, and reducing the graph density."
  (https://cambridge-intelligence.com/keylines/graph-visualization-techniques/) — **"combinations"**
  = collapse a group into one node, which for us is "collapse a cascade to its root".
- GPU paths if we stay all-in-browser: https://cosmos.gl/ (MIT, ours already),
  https://www.sigmajs.org/demo/index.html, https://www.graphistry.com/

---

## 3. Colour — categorical, dark background, hex values you can swatch

All hex values below were read out of the cited source on 2026-09-15, not recalled.

### Paul Tol — the best fit for "not muted, but not garish"
Source (PRIMARY): https://sronpersonalpages.nl/~pault/ · PDF https://sronpersonalpages.nl/~pault/data/colourschemes.pdf
The page states its schemes are "colour schemes that also work for colour-blind readers."

- **bright (7)** — `#4477AA` `#EE6677` `#228833` `#CCBB44` `#66CCEE` `#AA3377` `#BBBBBB`
- **high-contrast (3)** — `#004488` `#DDAA33` `#BB5566`
- **vibrant (7)** — `#EE7733` `#0077BB` `#33BBEE` `#EE3377` `#CC3311` `#009988` `#BBBBBB`
- **muted (10)** — `#CC6677` `#332288` `#DDCC77` `#117733` `#88CCEE` `#882255` `#44AA99` `#999933` `#AA4499` `#DDDDDD`
- **light (9)** — `#77AADD` `#EE8866` `#EEDD88` `#FFAABB` `#99DDFF` `#44BB99` `#BBCC33` `#AAAA00` `#DDDDDD`

The hex sequences above are as published on the page, read in page order. The scheme-name mapping is
Tol's standard naming; **confirm each grouping against the swatch images on the page or the PDF
before committing** — the page renders swatches, which is exactly the "look at it and choose" step
requested.

### Okabe-Ito — the colour-blind-safe standard (8)
`#E69F00` `#56B4E9` `#009E73` `#F0E442` `#0072B2` `#D55E00` `#CC79A7` (+ `#000000`, and `#999999` as
the common grey substitute for black on dark backgrounds).
- PRIMARY origin, palette figure, no hex table: https://jfly.uni-koeln.de/color/ — "For red,
  vermilion is used since it is recognizable also to protanopes."
- Hex values read from a package implementation (SECONDARY):
  https://malcolmbarrett.github.io/ggokabeito/reference/palette_okabe_ito.html
- Interactive simulation of all three CVD types: https://davidmathlogic.com/colorblind/
- **Dark-background caveat:** `#000000` is unusable on dark; swap it for `#999999`.

### Tableau 10 (10)
`#4e79a7` `#f28e2c` `#e15759` `#76b7b2` `#59a14f` `#edc949` `#af7aa1` `#ff9da7` `#9c755f` `#bab0ab`
Read from the d3-scale-chromatic source (SECONDARY; d3's implementation of the Tableau set):
https://github.com/d3/d3-scale-chromatic — file `src/categorical/Tableau10.js`, literal
`4e79a7f28e2ce1575976b7b259a14fedc949af7aa1ff9da79c755fbab0ab`.

### d3 category10 (10)
`#1f77b4` `#ff7f0e` `#2ca02c` `#d62728` `#9467bd` `#8c564b` `#e377c2` `#7f7f7f` `#bcbd22` `#17becf`
Same source, `src/categorical/category10.js`, literal
`1f77b4ff7f0e2ca02cd627289467bd8c564be377c27f7f7fbcbd2217becf`.

### ColorBrewer qualitative
Source (PRIMARY, machine-readable): https://colorbrewer2.org/ · data
`https://colorbrewer2.org/export/colorbrewer.json` (read directly on 2026-09-15).
- **Dark2 (8)**, `type: "qual"` — rgb values as published:
  `27,158,119` · `217,95,2` · `117,112,179` · `231,41,138` · `102,166,30` · `230,171,2` ·
  `166,118,29` · `102,102,102`
  → hex: `#1B9E77` `#D95F02` `#7570B3` `#E7298A` `#66A61E` `#E6AB02` `#A6761D` `#666666`
- **Set2 (8)**, `type: "qual"` — `102,194,165` · `252,141,98` · `141,160,203` · `231,138,195` ·
  `166,216,84` · `255,217,47` · `229,196,148` · `179,179,179`
  → hex: `#66C2A5` `#FC8D62` `#8DA0CB` `#E78AC3` `#A6D854` `#FFD947` `#E5C494` `#B3B3B3`
  (Set2 is the pastel one — likely too washed out on our dark canvas; Dark2 is the dark-bg choice
  of the two, despite the name.)
- Hex conversions above are arithmetic on the published rgb triples, not separately sourced.

### IBM Carbon
Data-visualisation palette guidance, including categorical: https://carbondesignsystem.com/data-visualization/color-palettes/
**UNVERIFIED — could not retrieve the categorical hex list.** The page's rendered HTML yielded only
UI-chrome tokens (`#161616`, `#0f62fe`, `#e0e0e0` …), not the categorical swatch values; the
categorical values load from a component rather than the page text. Open the page in a browser to
read the swatches. I did not guess them.

### Recommendation for our six edge types + node types
Hue = node TYPE, from **Tol bright** or **Okabe-Ito** (both colour-blind safe, both high-chroma
enough to pop on dark). Reserve `#BBBBBB`/`#999999` as the *dimmed* colour, never as a category.
Encode STATE on a separate channel — outline width, halo, opacity — per §2.

---

## 4. Bloom and Dgraph specifically — the interaction model, quoted

### Neo4j Bloom
Source: https://neo4j.com/docs/bloom-user-guide/current/bloom-visual-tour/bloom-scene-interactions/
and the default-action list at
https://neo4j.com/docs/bloom-user-guide/current/bloom-appendix/bloom-appendix/

| Gesture | Documented behaviour (verbatim) |
|---|---|
| Hover | "Hover over a node or a relationship to see its label and selected properties." |
| Single click | "Left-click on a single node or relationship to select or deselect it." (multi-select: hold Cmd or Ctrl) |
| Double click | "Double-click on a node or relationship to open the Inspector to inspect the element's details." |
| Right click | "Right-click anywhere on the scene to bring up context-sensitive menus for the object(s) clicked on." |
| Walk outward | `Expand` — "Expands all the neighbours of the selected nodes" |
| Show what is already known | `Reveal` — "Reveals all the selected nodes or relationships on the scene" |
| Trace a chain | `Path` — "Shows the shortest path between two selected nodes" |
| Prune | `Dismiss` — "Hides all selected nodes and relationships" |
| Focus | `Dismiss other nodes` — "Hides everything that is not selected" |
| Filtering | "all filtered elements are greyed out in the Scene, they are still visible but you cannot interact with them." |
| Label sizing | "The size of the text on nodes is dynamic in relation to the size of the node." |

Bloom also offers selective expansion by relationship type or neighbouring node type (Advanced
Expansion dialog), and hover properties are configurable per category via the Perspective drawer and
the Legend panel styling menu — both stated on the scene-interactions page.

**Neo4j Browser** (the free sibling, same house style) — source
https://neo4j.com/docs/browser-manual/current/operations/result-frames/:
- "Select a node or a relationship to view its properties."
- "If you double-click a node, you automatically expand it, and if you double-click it again, you
  undo the expansion."
- "Right-click a node to bring up the context menu. From the context menu, you can expand/collapse
  the node, dismiss or unpin it."
- "The nodes already have sensible captions assigned by the Browser, which auto-selects a property
  from the property list to use as a caption."
- Styling reference: https://neo4j.com/docs/browser-manual/current/operations/browser-styling/

> Note the **double-click divergence**: Browser double-click = *expand*, Bloom double-click =
> *inspect*. Pick one and be consistent; Browser's is the more useful default for a work graph.

### Dgraph Ratel — **PARTIAL / largely UNVERIFIED**
The official Graph-tab documentation is, in full, one sentence:
> "On this tab you can view the query results in a Graph format. This allows you to visualize the
> Nodes and their relations." — https://docs.dgraph.io/ratel/console/

That is the entire documented interaction model. I fetched the page HTML directly and it contains no
text on hover, click, double-click, colour assignment, or the side panel. Tutorial text confirms only
that nodes are clickable: "Just click on any of them, notice that the nodes are assigned UIDs"
(https://docs.dgraph.io/learn/data-engineer/get-started-with-dgraph/tutorial-1/).

Subset rendering and expansion are real but are evidenced by the issue tracker and forum rather than
docs: https://github.com/dgraph-io/ratel/issues/50 (request to *collapse* expanded nodes — i.e.
expansion exists and is one-way) and
https://discuss.hypermode.com/t/force-ratel-to-render-all-nodes/8398 (Ratel renders a subset of a
large result and offers to expand the remainder).

Source: https://github.com/hypermodeinc/ratel — "Ratel is the Dgraph IDE", "Dgraph Data Visualizer
and Cluster Manager", Apache-2.0 (licence confirmed via the GitHub API on `dgraph-io/ratel`).

**Conclusion to carry forward:** Dgraph Ratel is a *weaker* bar than Bloom, and its documentation
cannot supply an interaction contract. Bloom, plus Neo4j Browser for the double-click-to-expand
behaviour, is the bar worth copying.

---

## SELF-AUDIT

| Claim | Backing call in this session | Verdict |
|---|---|---|
| All 44 report URLs resolve | `curl -o /dev/null -w %{http_code} -L` sweep, all `200` | VERIFIED |
| Bloom hover/click/double-click/right-click wording | WebFetch of bloom-scene-interactions | VERIFIED |
| Bloom Expand/Reveal/Path/Dismiss/Dismiss-other wording | WebFetch of bloom-appendix | VERIFIED |
| Bloom filtering greys out elements; text size dynamic | WebFetch of bloom-scene-interactions | VERIFIED |
| Browser double-click expand/undo, right-click menu, captions | WebFetch of browser result-frames | VERIFIED |
| Ratel Graph-tab docs are one sentence | `curl` + `rg` over docs.dgraph.io/ratel/console HTML | VERIFIED |
| Ratel subset rendering / expand-remaining | GitHub issue 50 + Hypermode forum thread (both 200); not in docs | PARTIAL — evidenced outside official docs |
| Ratel is Apache-2.0, "Dgraph IDE" | GitHub API `dgraph-io/ratel` licence + WebFetch of hypermodeinc/ratel | VERIFIED |
| Obsidian Groups/filters/display/depth wording | WebFetch of obsidian.md/help/plugins/graph | VERIFIED |
| Cambridge Intelligence quotes (centrality, colour coding, filtering, combinations) | WebFetch of keylines techniques guide | VERIFIED |
| Tol hex values | `curl` + `rg` over sronpersonalpages.nl/~pault/ HTML | VERIFIED (values) |
| Tol scheme-name↔group mapping | `rg` found scheme names but not a name→hex binding in text | PARTIAL — flagged in §3, confirm on the swatch page |
| Okabe-Ito hex values | `curl` + `rg` over ggokabeito reference page | VERIFIED (secondary source, labelled) |
| Okabe-Ito origin / vermilion rationale | WebFetch of jfly.uni-koeln.de/color | VERIFIED (primary) |
| Tableau10 + category10 hex strings | `curl` of d3-scale-chromatic raw source files | VERIFIED |
| ColorBrewer Dark2 / Set2 rgb triples, `type: "qual"` | `curl` of colorbrewer.json + `rg` | VERIFIED (hex = arithmetic conversion, stated) |
| IBM Carbon categorical hex values | `curl` + `rg` returned only UI-chrome tokens | UNVERIFIED — could not retrieve; stated as such, not guessed |
| Licences: cytoscape.js MIT, sigma.js MIT, G6 MIT, vis-network Apache-2.0, cosmos.gl MIT, Gephi GPL-3.0, PyGraphistry BSD-3 | GitHub REST API `spdx_id` per repo | VERIFIED |
| Graphia licence | GitHub API returned no `spdx_id` | UNVERIFIED — stated as such |
| Bloom successor product naming | Not attempted beyond a note | UNVERIFIED — explicitly not claimed |
| Holten edge-bundling PDF reachable | `curl` of aviz.fr mirror, 200 | VERIFIED (the win.tue.nl original 301s away; ACM DL returns 403 to automated fetch) |

**Process notes.** No listening socket was bound; no git mutation; only the one report file was
written. The command gate refused two `curl` loops whose user-agent string contained parentheses —
re-run without them, no capability was routed around. Reads used `Read`/`WebFetch`; `curl`+`rg` was
used only to fetch and locate within *remote* documents, never to read a repository file. I received
no mid-session instruction preferring shell tools over the built-ins.
