# Graph library confirmation — cosmos.gl vs alternatives

Access date for every citation below: **2026-09-15**. Sources labelled PRIMARY (registry API,
upstream repo API, package bytes on disk, vendor's own site) or SECONDARY.

## RECOMMENDATION

**KEEP `@cosmos.gl/graph`. Bump 3.3.0 → 3.4.1. Do not switch renderers.**

The decisive fact is that the "click a node, highlight its multi-hop neighbourhood, dim the rest"
feature is **already in cosmos.gl's shipped API and is not something we would have to hand-build**:
`highlightedPointIndices` (config-driven greyout of everything else) plus
`getNeighboringPointIndices()` (one hop, iterate for N hops). Both are present in the **3.3.0
bytes already installed locally**. The only thing cosmos.gl genuinely does not do is **render text
labels** — that is DOM/overlay work we owe regardless of renderer choice, and it is the same work
under sigma.js.

The honest tradeoff is stated in §3 and §6.

---

## 1. `@cosmos.gl/graph` — is it still right?

| Fact | Value | Source |
|---|---|---|
| Latest stable | **3.4.1**, published **2026-08-13T15:37:50.147Z** | PRIMARY npm registry, `npm view @cosmos.gl/graph time` |
| Newer, NOT stable | `3.5.0-beta.1` (2026-08-27), `3.5.0-beta.2` (2026-09-08) — `dist-tags.latest` = `3.4.1` | PRIMARY npm registry |
| Licence | **MIT** (`"license": "MIT"` in package.json; `LICENCE` file begins `MIT License`) | PRIMARY package bytes, `node_modules/@cosmos.gl/graph/package.json` + `LICENCE` |
| Repo licence | `license=MIT`, `archived=false`, stars 1271, open issues 15 | PRIMARY GitHub API `/repos/cosmosgl/graph` |
| Maintenance | `pushed_at = 2026-09-15T12:25:32Z` (today). Commits within the last week: `2026-09-13 docs(force): state the collision deep dive's two exceptions…`, `2026-09-10 docs(force): add the collision-force deep dive…`, `2026-09-09 fix(build): import gl-bench's ES entry — bundlers skip its export-less script` | PRIMARY GitHub API `/commits` |
| Release cadence | v3.0.0 2026-06-17 → v3.1 2026-06-30 → v3.2 2026-07-09 → v3.3 2026-07-12 → v3.4 2026-07-27 → 3.4.1 2026-08-13. Six stable releases in two months. | PRIMARY GitHub releases + npm `time` |
| Advisories | **ZERO** — OSV `POST /v1/query {"package":{"name":"@cosmos.gl/graph","ecosystem":"npm"}}` → `{}`. Positive control: same query for `lodash@4.17.15` returned `GHSA-29mw-wpgm-hmr9`, so the zero is a real zero, not a broken query. | PRIMARY OSV API |
| 72h rule | 3.4.1 is ~33 days old. **Clears §2's 72h window.** | derived from the release date above |

### TypeScript: real, and effectively `any`-free

`package.json` declares `"types": "dist/index.d.ts"`. The file exists on disk at **37.3K**, alongside
`config.d.ts` (32.8K), `helper.d.ts` (4.0K), `variables.d.ts` (4.1K).

`any` count across all four shipped declaration files: **7 total, all inside prose doc-comments,
zero in any type position.**

- `index.d.ts` — 5 hits, e.g. line 5 `/** Current graph configuration. Always fully populated with default values for any unset properties. */`; line 720 `/** Clear the pending touch/pen long-press timer, if any. */`
- `config.d.ts` — 2 hits, line 373 `* When set to \`false\`, right-clicking will not trigger any repulsion force.` and line 718 `* All properties are optional — any omitted properties will use their default values.`

Representative real signatures, verbatim from `dist/index.d.ts`:

```ts
getNeighboringPointIndices(pointIndices: number | number[]): number[];
getConnectedLinkIndices(pointIndices: number | number[]): number[];
getConnectedPointIndices(linkIndices: number | number[]): number[];
findPointsInRect(rect: [[number, number], [number, number]]): number[];
findPointsInPolygon(polygonPath: [number, number][]): number[];
setPointColors(pointColors: Float32Array): void;
getTrackedPointPositionsMap(): ReadonlyMap<number, [number, number]>;
fitViewByPointIndices(indices: number[], duration?: number, padding?: number, enableSimulation?: boolean): void;
```

Verdict: **VERIFIED — first-class, concrete, `no-any`-ban compliant.** The library is authored in TS
(`"lint": "eslint --cache ./src --ext .ts"`, `vite-plugin-dts` in devDependencies) — declarations are
generated from source, not hand-written or DefinitelyTyped.

### Documented scale

> "enables the real-time simulation of network graphs consisting of hundreds of thousands of points and links on modern hardware."
> — PRIMARY, `README.md` at tag `v3.4.1`, https://raw.githubusercontent.com/cosmosgl/graph/v3.4.1/README.md

**No published third-party benchmark with numbers was located.** Our 200–3000-now / 10k-target range
is one to two orders of magnitude below the claim. UNVERIFIED: any independent FPS/load benchmark for
cosmos.gl 3.4.1 — our own DL-104-fixture capture is the only measurement that will bind here, and
DL-323 item 3 already requires the scale spec to take the candidate version as input.

### What it GIVES us (all verified in the shipped `.d.ts`)

- **Hit-testing: YES.** `onPointClick?: (index: number, pointPosition: [number, number], event: MouseEvent) => void;`, `onPointMouseOver`, `onPointMouseOut`, `onLinkClick`, `onLinkMouseOver`, `onBackgroundClick`, `onPointContextMenu`, plus `onMouseMove`. 27 typed `on*` callbacks in `config.d.ts`. The README lists "Optimized hover detection" as a v3 feature.
- **Neighbourhood query: YES, one hop.** `getNeighboringPointIndices(pointIndices: number | number[]): number[]` — accepts an array, so N-hop = call it N times on the accumulating frontier.
- **Dim-the-rest highlight: YES, declarative.** `config.d.ts:142-148`:
  > `Array of point indices to highlight. When set, all points NOT in this array will be greyed out. An empty array [] activates highlighting with all points greyed out. Set to undefined to clear highlighting and show all points normally.`
  with `pointGreyoutColor?: string | [number,number,number,number]`, `pointGreyoutOpacity?: number`, `linkGreyoutOpacity: number`. README v3 feature list: *"Config-driven highlighting — imperative selection methods replaced by `highlightedPointIndices`, `highlightedLinkIndices`, and `outlinedPointIndices` config properties."*
- **Selection affordances: YES.** `focusedPointIndex?: number` + `focusedPointRingColor`, `outlinedPointRingColor`, `renderHoveredPointRing`, `hoveredPointCursor`, `focusedLinkIndex`, `focusedLinkWidthIncrease`.
- **Rect/lasso filtering: YES.** `findPointsInRect`, `findPointsInPolygon`.
- **Label positioning support: YES (positions, not glyphs).** `trackPointPositionsByIndices(indices: number[]): void`, `getTrackedPointPositionsMap()`, `getSampledPoints()`. README: *"Link sampling — sample visible links on screen with `getSampledLinks()` and `getSampledLinkPositionsMap()` for rendering labels or overlays along links."*

### What it does NOT do — be specific

1. **It renders NO text labels.** Zero label-rendering API in `index.d.ts`/`config.d.ts`; the only
   `label` occurrences are a doc-comment aside (`index.d.ts:530`, "…e.g. hide its label…") and the
   README's link-sampling line telling you to render them yourself. The upstream demo uses
   `@interacta/css-labels`, which is a **devDependency, not a dependency** — it ships nothing.
   → **We own the DOM label overlay.**
2. **Multi-hop is not a single call.** `getNeighboringPointIndices` is one hop. N-hop BFS is ours
   (~15 lines over a `Set`).
3. **No data model.** cosmos.gl eats `Float32Array`s of positions/colors/sizes and a links array. No
   attribute store, no query language, no `graph.filterNodes(...)`. Filtering is ours — though
   `highlightedPointIndices` + opacity is the *rendering* half of filtering, already given.
4. **No layouts other than its force simulation.** No hierarchical/dagre/circular layout.
5. **Untagged release.** GitHub has releases only through `v3.4.0` (2026-07-27); **3.4.1 exists on
   npm but has no GitHub release entry**. Minor governance smell, not a defect.

---

## 2. Alternatives on our criteria

All version/licence/date cells: PRIMARY npm registry (`npm view`), 2026-09-15. Advisory column:
PRIMARY OSV API with the lodash positive control described above.

| Library | Latest + date | Licence | TypeScript | Render | Node ceiling (cited) | Neighbourhood-highlight / labels / filtering |
|---|---|---|---|---|---|---|
| **@cosmos.gl/graph** | **3.4.1**, 2026-08-13 | MIT | **Native TS, 7 `any` all in comments** | WebGL2 (luma.gl 9.3) | "hundreds of thousands of points and links" (README v3.4.1) | highlight **BUILT IN**; labels **MUST BUILD**; filtering = own data + built-in greyout |
| **sigma.js + graphology** | sigma **3.0.3**, 2026-04-30; graphology **0.26.0**, 2025-01-26 | MIT / MIT | **Native TS. `settings.d.ts`: 0 `any` in 87 lines. `types.d.ts`: 3 `any` in 136, all opt-out generics** | WebGL | "a JavaScript library aimed at visualizing graphs of thousands of nodes and edges" (sigmajs.org) | highlight **BUILT IN** (`nodeReducer`/`edgeReducer`); labels **BUILT IN** (`renderLabels: boolean`); filtering via graphology |
| **cytoscape.js** | **3.34.3**, 2026-09-07 | MIT | Bundled `index.d.ts`, **96 `any` in 6650 lines** incl. `type CssStyleDeclaration = any;` and `[key: string]: any;` | Canvas 2D | no numeric claim published; mitigations `hideEdgesOnViewport`, `textureOnViewport` | neighbourhood **BUILT IN** (`.neighborhood()`, `bfs`); labels **BUILT IN** (stylesheet `'label': 'data(id)'`); filtering **BUILT IN** (selectors) |
| **@antv/g6** | `dist-tags.latest` = **5.1.1**, npm 2026-05-08 (GH release 2026-04-17). ⚠ **5.3.1 was published 2026-05-19 but is NOT tagged `latest`** | MIT | Native TS. `runtime/graph.d.ts`: **2 `any` in 1332 lines** | Canvas/SVG/WebGL via G | no primary numeric claim retrieved | full toolkit (behaviors/plugins) — not byte-verified here |
| **react-force-graph** | **1.48.2**, 2026-02-04 | MIT | ships `dist/react-force-graph.d.ts` | 2D canvas / 3D WebGL | no primary claim retrieved | wrapper over force-graph; highlight is a documented recipe, not a config flag |
| **3d-force-graph** | **1.80.0** | MIT | ships `.d.ts` | three.js WebGL | no primary claim retrieved | 3D — wrong shape for a code/doc knowledge graph |
| **vis-network** | **10.1.2**, 2026-08-19 | **(Apache-2.0 OR MIT)** | ships `declarations/index.d.ts` | Canvas 2D | no primary claim retrieved | selection + labels built in; canvas ceiling well below 10k |
| **d3-force + custom** | **3.0.0**, 2021-06-05 (**>5yr old**) | ISC | **No `types` field** — needs `@types/d3-force` (DefinitelyTyped) | none (layout only) | n/a | **everything must be written** |
| **Ogma** (commercial) | **6.0.9** | proprietary, not on npm (`@linkurious/ogma` → npm 404) | "provides Typescript definitions for fast integration with Angular 2" | "WebGL-first rendering engine" | "Visualize 25,000 nodes in less than 1 second"; "Display 10,000 nodes in just 1 second" | full toolkit |
| **yFiles for HTML** (commercial) | version not retrieved | proprietary | vendor claims TS support | SVG/Canvas/WebGL | not retrieved | full toolkit + the best layout engine in the field |

Advisories (OSV, 2026-09-15): `@cosmos.gl/graph` `{}`, `sigma` `{}`, `cytoscape` `{}`. All real zeros
against the lodash control.

⚠ **`npm view yfiles` returns `0.9.95` MIT.** That is **NOT** yWorks' product — yFiles for HTML is
distributed from yWorks' own registry. Do not install the npm `yfiles` package believing it is theirs.

---

## 3. THE DECISIVE QUESTION — least code for click → multi-hop highlight → dim → hover labels → filter

**Plain answer: cosmos.gl is a renderer, BUT it is not a bare renderer.** It already ships the two
pieces that would otherwise be the expensive part of this feature:

| Feature piece | cosmos.gl 3.3.0 (installed) | sigma.js 3.0.3 | cytoscape 3.34.3 |
|---|---|---|---|
| Click hit-test on a node | `onPointClick` — **given** | `clickNode` event — given | `cy.on('tap','node')` — given |
| 1-hop neighbours | `getNeighboringPointIndices()` — **given** | `graph.neighbors()` — given | `.neighborhood()` — given |
| N-hop BFS | **~15 lines, ours** | `graphology-traversal` `bfsFromNode` (MIT, 0.3.1) — given | `cy.elements().bfs()` — given |
| Dim everything else | `highlightedPointIndices` + `pointGreyoutOpacity` — **given, declarative** | `nodeReducer`/`edgeReducer` — given | `.addClass('dimmed')` + stylesheet — given |
| Hover/readable labels | **NOT GIVEN — DOM overlay, ours** (positions given via `trackPointPositionsByIndices`) | `renderLabels: boolean` — **given** | stylesheet `label` — given |
| Filtering | our data layer + given greyout | graphology + reducers | selectors — given |
| 10k nodes at 60fps | **yes, WebGL, the design point** | plausible (WebGL, "thousands") | **doubtful — Canvas 2D** |

**So: keeping cosmos means hand-building exactly ONE thing — the text-label overlay.** Not the
interaction layer. Realistic scope of what we write:

- N-hop BFS over `getNeighboringPointIndices` — **~15-25 lines**
- Wire click → BFS → `setConfigPartial({ highlightedPointIndices, focusedPointIndex })` — **~20-40 lines**
- DOM label overlay driven by `trackPointPositionsByIndices` + `getTrackedPointPositionsMap` on
  `onZoom`/`onSimulationTick` — **~120-200 lines**, the real cost, and the piece that needs care
  (culling, collision, zoom thresholds)

**And a large amount of this is already written or nearly written in this repo.** `app/package.json`
already pins **`sigma@3.0.3` (line 107), `graphology@0.26.0` (line 101),
`graphology-layout-forceatlas2@0.10.1`** alongside `@cosmos.gl/graph@3.3.0` (line 59), and
`app/src/features/graph/sigmaSettings.ts` (189 lines) already implements
*"the selection/fold-aware reducers … the reducers additionally drive selection HIGHLIGHT/DIM + fold
HIDE"*. **It has ZERO importers** — `rg 'sigmaSettings' src tests` matches only the file itself;
`sigma` is imported only by `src/features/graph/spike/GraphSpike.tsx` and `spike/fpsProbe.ts`. The
shipped renderer is cosmos (`GraphCanvas.tsx`, 950 lines) and it already drives `focusedPointIndex`
(line 180) but **never `highlightedPointIndices`** — the neighbourhood feature is simply unbuilt, not
unavailable.

That is the whole picture: **a dead sigma spike, a live cosmos renderer, and an unused cosmos API
that does the thing the developer is asking for.**

Switching to sigma buys built-in labels and costs a rewrite of a 950-line live component plus the
WebGL-scale question re-opened at 10k. **It is not worth it for one overlay.**

---

## 4. Commercial options

### yFiles for HTML (yWorks) — prices ARE published

PRIMARY: https://www.yfiles.com/pricing (accessed 2026-09-15). Annual Term License, royalty-free:

| Tier | Price |
|---|---|
| Single Developer | **"€9 200 $11 000 per year"** |
| Project License | **"€18 400 $22 000 per year"** |
| Site License | **"€55 200 $66 000 per year"** |
| Custom Solutions | *"If the Term License isn't the right fit, please get in touch—we'll find an individual solution together."* |

Licence terms (SECONDARY — vendor licence-types pages via search, not fetched directly):
Single Developer = one named developer, serve from up to one authorised domain. Project = up to three
developers on one authorised application, up to two domains. Site = multiple developers at one site,
multiple projects, up to four domains. Evaluation is free of charge.

**What the paid tier buys that free ones do not:** yFiles' layout engine (orthogonal, hierarchical,
organic, tree, edge routing with real port/label placement and overlap removal) is materially ahead
of anything in the MIT ecosystem, plus commercial support and an indemnified licence.
**Irrelevant to us** — our need is a force-directed knowledge graph, which is the one layout family
the free libraries do well.

### Ogma (Linkurious) — prices NOT published

PRIMARY: https://linkurious.com/ogma/ and https://doc.linkurious.com/ogma/latest/ (accessed
2026-09-15). Version **6.0.9**.

- Pricing: **not published.** *"Ogma is a commercial JavaScript library"*, gated behind *"30-day Free Trial"* / trial request.
- Rendering: *"WebGL-first rendering engine"*.
- Scale: *"Visualize 25,000 nodes in less than 1 second"*; *"Display 10,000 nodes in just 1 second"*; *"display and interact with large-scale graphs up to 40x faster than other solutions"*. All vendor marketing, no method published.
- TypeScript: *"provides Typescript definitions for fast integration with Angular 2"* — the Angular-2 phrasing suggests stale copy.
- Not on npm: `npm view @linkurious/ogma` → **404**.

**What the paid tier buys:** a complete toolkit (layouts, clustering, geo mode, timeline, badges,
halos, export) plus support. **Ogma's own headline number, 25,000 nodes, is below cosmos.gl's
claimed range** — so it does not even buy us scale.

**Neither is worth buying for our shape of problem.** A licence that cannot be redistributed is also
friction for an Apache-2.0 open-source desktop app.

---

## 5. TypeScript quality — top 3, actual shipped bytes

**1. `@cosmos.gl/graph` 3.3.0 — BEST.** 7 `any`, all in prose comments, none in a type position.
Signatures quoted in §1. Generated from TS source. **Passes a `no-any` ban outright.**

**2. `sigma` 3.0.3 — VERY GOOD.** `dist/declarations/src/settings.d.ts`: **0 `any` in 87 lines**.

```ts
nodeReducer: null | ((node: string, data: N) => Partial<NodeDisplayData>);
edgeReducer: null | ((edge: string, data: E) => Partial<EdgeDisplayData>);
renderLabels: boolean;
enableEdgeEvents: boolean;
```

`dist/declarations/src/sigma.d.ts`: **0 `any`**, fully generic:

```ts
export default class Sigma<N extends Attributes = Attributes, E extends Attributes = Attributes, G extends Attributes = Attributes> extends TypedEventEmitter<SigmaEvents> {
```

`types.d.ts` has 3, all deliberate escape hatches with defaults:
`export type PlainObject<T = any> = {`, `[others: string]: any;`, `export type Listener = (...args: any[]) => void;`.

**3. `cytoscape` 3.34.3 — WORST OF THE THREE.** `index.d.ts`, **96 `any` in 6650 lines**, in real
type positions:

```ts
declare function cytoscape(type: string, name: string, registrant: any): void;
type CssStyleDeclaration = any;
[key: string]: any;
```

Element data is effectively untyped. **Under a `no-any` ban this is the disqualifier**, independent
of the Canvas-2D scale question.

(`@antv/g6` 5.1.1 also types well — `runtime/graph.d.ts`, 2 `any` in 1332 lines:
`getElementRenderStyle(id: ID): Record<string, any>;` and
`off(eventName: string, callback: (...args: any[]) => void): this;` — but its `latest` dist-tag
sitting two minors behind a published 5.3.1 is an unexplained supply-chain signal.)

---

## 6. The honest tradeoff

**What we give up by keeping cosmos.gl:** built-in label rendering. sigma.js would hand us
`renderLabels: boolean` and a label-collision grid for free; we will write and maintain an overlay
(~120-200 lines) plus its zoom/cull policy, and it is the piece most likely to look bad before it
looks excellent.

**What we keep:** a live 950-line renderer, WebGL2/luma.gl headroom an order of magnitude above our
10k target, the cleanest TypeScript of any candidate, MIT, zero advisories, an upstream pushing
commits today, and a declarative `highlightedPointIndices` greyout that is *better* than sigma's
per-frame reducer for exactly our use case — one config call, no per-frame closure.

**What we would be buying with a switch:** one overlay's worth of code, paid for with a full
component rewrite and a re-opened scale question. That trade is bad.

### Actions

1. **Bump `@cosmos.gl/graph` 3.3.0 → 3.4.1** in `app/package.json:59` (DL-323 item 3). Clears 72h
   (released 2026-08-13, ~33 days). Zero OSV advisories. `3.5.0-beta.2` is **beta — do not take it.**
2. **Build the neighbourhood highlight on `highlightedPointIndices`**, not on a bespoke colour path.
   N-hop BFS over `getNeighboringPointIndices`.
3. **Build the DOM label overlay** on `trackPointPositionsByIndices` /
   `getTrackedPointPositionsMap`.
4. **Resolve the dead sigma tree.** `sigma@3.0.3`, `graphology@0.26.0`,
   `graphology-layout-forceatlas2@0.10.1` and `sigmaSettings.ts` are carried but unimported outside
   `spike/`. Either delete them with the spike, or record a `WHY` in the catalog. Carrying an unused
   renderer pins a dependency nobody is watching. **This is a FINDING, not an edit I made.**

---

## SELF-AUDIT

| # | Claim | Verdict | Backing call |
|---|---|---|---|
| 1 | cosmos.gl latest stable = 3.4.1, 2026-08-13 | VERIFIED | `npm view @cosmos.gl/graph version time` |
| 2 | 3.5.0-beta.1/.2 exist, latest tag = 3.4.1 | VERIFIED | same |
| 3 | cosmos.gl licence MIT | VERIFIED | package.json bytes + `LICENCE` head + GitHub API |
| 4 | Repo active, pushed 2026-09-15, 3 commits within a week | VERIFIED | GitHub API `/repos` + `/commits` |
| 5 | `dist/index.d.ts` real, 37.3K, 4 `.d.ts` files | VERIFIED | `ls -la node_modules/@cosmos.gl/graph/dist/` |
| 6 | 7 `any` total, all in comments | VERIFIED | `rg -c`/`rg -n '\bany\b'` over all 4 files |
| 7 | Signatures quoted (getNeighboringPointIndices etc.) | VERIFIED | `rg -n` on `index.d.ts` |
| 8 | `highlightedPointIndices` greys out non-members | VERIFIED | `Read config.d.ts:142-148` verbatim |
| 9 | Greyout colour/opacity config exists | VERIFIED | `Read config.d.ts:62-82` |
| 10 | 27 typed `on*` callbacks incl. `onPointClick` | VERIFIED | `rg -n 'on[A-Z][a-zA-Z]*\?:' config.d.ts` |
| 11 | cosmos renders NO labels | VERIFIED | `rg -in 'label'` over `index.d.ts`+`config.d.ts` = 1 comment hit; README's only label line delegates to caller |
| 12 | `@interacta/css-labels` is a devDependency | VERIFIED | package.json bytes |
| 13 | README scale quote "hundreds of thousands" | VERIFIED | WebFetch raw README at tag v3.4.1 |
| 14 | README v3 highlighting feature quote | VERIFIED | same fetch |
| 15 | 3.4.1 has no GitHub release entry (releases stop at v3.4.0) | VERIFIED | GitHub API `/releases?per_page=6` |
| 16 | Zero OSV advisories for cosmos.gl / sigma / cytoscape | VERIFIED | OSV API + lodash positive control returning GHSA-29mw-wpgm-hmr9 |
| 17 | sigma 3.0.3 (2026-04-30), graphology 0.26.0 (2025-01-26), MIT | VERIFIED | `npm view` version/time/license |
| 18 | sigma `settings.d.ts` 0 `any`; reducers + `renderLabels` signatures | VERIFIED | curl unpkg + `rg` |
| 19 | sigma `types.d.ts` 3 `any`, all escape hatches | VERIFIED | curl unpkg + `rg -n` |
| 20 | cytoscape 3.34.3 (2026-09-07) MIT; 96 `any` in 6650 lines | VERIFIED | `npm view` + curl unpkg index.d.ts + `rg -c`/`wc -l` |
| 21 | cytoscape is Canvas-based, has `.neighborhood()`, stylesheet labels | PARTIAL | WebFetch js.cytoscape.org — summariser paraphrased more than it quoted; rendering tech inferred from its own canvas references, not a byte-verified quote |
| 22 | G6 latest tag 5.1.1 while 5.3.1 published 2026-05-19 | VERIFIED | `npm view @antv/g6 dist-tags` + `time` |
| 23 | G6 `runtime/graph.d.ts` 2 `any` in 1332 lines | VERIFIED | curl unpkg + `rg` |
| 24 | react-force-graph 1.48.2 / 3d-force-graph 1.80.0 / vis-network 10.1.2 / d3-force 3.0.0 versions+licences | VERIFIED | `npm view` for each |
| 25 | d3-force has no `types` field | VERIFIED | `npm view d3-force types` returned no key |
| 26 | yFiles prices €9 200 / €18 400 / €55 200 | VERIFIED | WebFetch https://www.yfiles.com/pricing |
| 27 | yFiles licence tier *terms* (domains, dev counts) | **SECONDARY** | WebSearch summary of yworks licence-types pages; the tier pages themselves were NOT fetched |
| 28 | yFiles current version number | **UNVERIFIED — could not retrieve.** Product page fetch returned no version; I did not locate a primary version statement | — |
| 29 | npm `yfiles@0.9.95` is not yWorks' product | PARTIAL | `npm view yfiles` confirms the package+version exists and is MIT; that it is unrelated to yWorks is an inference from yWorks distributing from their own registry, not a fetched vendor statement |
| 30 | Ogma 6.0.9, WebGL-first, 25k/10k node claims, TS-definitions claim, no published price | VERIFIED | WebFetch doc.linkurious.com/ogma/latest/ + linkurious.com/ogma/ |
| 31 | `@linkurious/ogma` not on npm | VERIFIED | `npm view` → E404 |
| 32 | Ogma neighbour/selection API details | **UNVERIFIED — could not retrieve.** api.html returned navigation chrome only; I did not reach the traversal/selection pages | — |
| 33 | app pins cosmos 3.3.0 (line 59), sigma 3.0.3 (107), graphology 0.26.0 (101) | VERIFIED | `rg -n` on `app/package.json` |
| 34 | `sigmaSettings.ts` has zero importers; sigma imported only in `spike/` | VERIFIED | `rg -n 'sigmaSettings' src tests` (self only) + `rg -ln 'from "sigma'` |
| 35 | `GraphCanvas.tsx` 950 lines, uses `focusedPointIndex` (line 180), never `highlightedPointIndices` | VERIFIED | `wc -l` + `rg -n` on the file |
| 36 | Line-count estimates for BFS / wiring / label overlay | **ESTIMATE, NOT MEASURED.** Engineering judgement from the API surface; no prototype was built | — |
| 37 | "cosmos.gl scales to 10k at 60fps for us" | **UNVERIFIED.** Only the vendor's README claim exists; our own DL-104-fixture capture is the binding evidence and has not been run against 3.4.1 | — |
| 38 | vis-network / react-force-graph / 3d-force-graph / G6 node ceilings | **UNVERIFIED — no primary numeric claim retrieved for any of them.** Table cells say so | — |

**Shell-I/O instruction:** I received no mid-session instruction preferring `cat`/`sed`/heredoc over
the built-in tools. All file reads used `Read`; all searches used `rg`; the one file written is the
one this dispatch named. `python3 -c` was **denied at the permission layer** on my first registry
query; I did not route around it — I re-ran the query through `npm view` and `jq`.
