// The explainer engine: renders one page from the page data the build inlines (see README.md).
// It builds the DOM with createElement and textContent only, so page text is never parsed as HTML.
// It fetches nothing and reports nothing: a page works offline.

export interface CardRef {
  key: string;
  title: string;
}

export type Block =
  | { type: "p"; text: string }
  | { type: "code"; paths: string[] }
  | { type: "quote"; text: string; by?: string; card?: CardRef }
  | { type: "table"; head: string[]; rows: string[][] }
  | { type: "list"; items: string[] };

export type NodeKind = "step" | "decision" | "diff" | "end" | "note";

export interface PageNode {
  id: string;
  kind?: NodeKind;
  label: string;
  hover: { title?: string; text: string };
  dive?: Block[];
}

export interface Lane {
  id: string;
  title: string;
  caption?: string;
  nodes: PageNode[];
}

export interface Edge {
  from: string;
  to: string;
  label?: string;
}

export interface Section {
  title: string;
  blocks: Block[];
}

export interface Page {
  title: string;
  lead?: string;
  abstract: string[];
  lanes: Lane[];
  edges: Edge[];
  deep?: Section[];
}

const KIND_NAME: Record<NodeKind, string> = {
  step: "Step",
  decision: "Decision",
  diff: "Difference",
  end: "End",
  note: "Open question",
};

const SVG = "http://www.w3.org/2000/svg";
const HOVER_DELAY_MS = 100;
/** The backtick that marks a code span in page text. */
const TICK = String.fromCharCode(96);

type Attrs = Record<string, string>;

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attrs: Attrs = {},
  ...kids: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  for (const kid of kids) e.append(kid);
  return e;
}

function svg(tag: string, attrs: Attrs = {}): SVGElement {
  const e = document.createElementNS(SVG, tag) as SVGElement;
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  return e;
}

/** Page text with code spans: each pair of backticks becomes a code element. */
function inline(text: string): DocumentFragment {
  const frag = document.createDocumentFragment();
  text.split(TICK).forEach((part, i) => {
    if (part === "") return;
    frag.append(i % 2 === 1 ? el("code", {}, part) : part);
  });
  return frag;
}

function para(text: string, cls?: string): HTMLParagraphElement {
  const p = el("p", cls ? { class: cls } : {});
  p.append(inline(text));
  return p;
}

function renderBlock(b: Block): HTMLElement {
  switch (b.type) {
    case "p":
      return para(b.text);
    case "code": {
      const ul = el("ul", { class: "paths" });
      for (const p of b.paths) ul.append(el("li", {}, el("code", {}, p)));
      return ul;
    }
    case "quote": {
      const q = el("blockquote", {});
      q.append(para(b.text));
      const who: (Node | string)[] = [];
      if (b.by) who.push(b.by);
      if (b.card) {
        if (who.length) who.push(", on ");
        who.push(el("span", { class: "card" }, b.card.title, " ", el("code", {}, b.card.key)));
      }
      if (who.length) q.append(el("footer", {}, "— ", ...who));
      return q;
    }
    case "table": {
      const t = el("table", {});
      const tr = el("tr", {});
      for (const h of b.head) tr.append(el("th", { scope: "col" }, inline(h)));
      t.append(el("thead", {}, tr));
      const body = el("tbody", {});
      for (const row of b.rows) {
        const r = el("tr", {});
        for (const c of row) r.append(el("td", {}, inline(c)));
        body.append(r);
      }
      t.append(body);
      return el("div", { class: "table-wrap" }, t);
    }
    case "list": {
      const ul = el("ul", {});
      for (const i of b.items) ul.append(el("li", {}, inline(i)));
      return ul;
    }
  }
}

interface Placed {
  node: PageNode;
  lane: Lane;
  button: HTMLButtonElement;
}

interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
  cy: number;
}

function mount(page: Page, root: HTMLElement): void {
  const placed = new Map<string, Placed>();
  const finePointer = window.matchMedia("(hover: hover) and (pointer: fine)");
  let lastPointer = "mouse";
  let armed: string | null = null;
  let hoverTimer = 0;
  let open: string | null = null;
  let opener: HTMLElement | null = null;

  // Top bar: Back and the breadcrumb. The top-right corner stays free (the CSS pads it).
  const back = el("button", { class: "back", type: "button" }, "← Back");
  const crumbs = el("ol", { class: "crumbs" });
  const nav = el("nav", { class: "topbar", "aria-label": "Where you are" }, back, crumbs);

  const header = el("header", { class: "intro" }, el("h1", { id: "page-title" }, page.title));
  if (page.lead) header.append(para(page.lead, "lead"));
  const abstract = el("div", { class: "abstract" });
  for (const p of page.abstract) abstract.append(para(p));
  header.append(abstract);

  // The map: lanes of node buttons over one SVG layer of arrows.
  const map = el("section", { class: "map", "aria-label": "Map" });
  const edgeLayer = svg("svg", { class: "edges", "aria-hidden": "true" });
  const defs = svg("defs");
  for (const [id, cls] of [
    ["arrow", "head"],
    ["arrow-lit", "head lit"],
  ]) {
    const m = svg("marker", {
      id,
      viewBox: "0 0 10 10",
      refX: "9",
      refY: "5",
      markerWidth: "7",
      markerHeight: "7",
      orient: "auto-start-reverse",
    });
    m.append(svg("path", { d: "M0,0 L10,5 L0,10 z", class: cls }));
    defs.append(m);
  }
  edgeLayer.append(defs);
  const edgeGroup = svg("g");
  edgeLayer.append(edgeGroup);
  map.append(edgeLayer);
  const lanesEl = el("div", { class: "lanes" });
  map.append(lanesEl);

  const laneEls = new Map<Lane, HTMLElement>();
  const kinds = new Set<NodeKind>();
  for (const lane of page.lanes) {
    const headId = "lane-" + lane.id;
    const laneEl = el("section", { class: "lane", "aria-labelledby": headId });
    laneEl.append(el("h2", { id: headId }, lane.title));
    if (lane.caption) laneEl.append(para(lane.caption, "caption"));
    const list = el("ol", { class: "nodes" });
    for (const node of lane.nodes) {
      const kind = node.kind ?? "step";
      kinds.add(kind);
      const b = el("button", {
        type: "button",
        class: "node kind-" + kind,
        "data-id": node.id,
        "aria-label": KIND_NAME[kind] + ": " + node.label.split(TICK).join(""),
        "aria-haspopup": "dialog",
      });
      if (kind === "decision") {
        const shape = svg("svg", {
          class: "diamond",
          viewBox: "0 0 100 100",
          preserveAspectRatio: "none",
          "aria-hidden": "true",
        });
        shape.append(svg("polygon", { points: "50,1 99,50 50,99 1,50" }));
        b.append(shape);
      }
      if (kind === "diff") b.append(el("span", { class: "mark", "aria-hidden": "true" }, "≠"));
      b.append(el("span", { class: "label" }, inline(node.label)));
      list.append(el("li", {}, b));
      placed.set(node.id, { node, lane, button: b });
    }
    laneEl.append(list);
    lanesEl.append(laneEl);
    laneEls.set(lane, laneEl);
  }

  const legend = el("ul", { class: "legend", "aria-label": "Kinds of box" });
  for (const k of ["step", "decision", "diff", "end", "note"] as NodeKind[]) {
    if (!kinds.has(k)) continue;
    legend.append(el("li", {}, el("span", { class: "swatch kind-" + k, "aria-hidden": "true" }), KIND_NAME[k]));
  }

  const deep = el("section", { class: "deep", "aria-label": "Deep dive" });
  if (page.deep?.length) {
    deep.append(el("h2", {}, "Deep dive"));
    for (const s of page.deep) {
      const d = el("details", {}, el("summary", {}, s.title));
      for (const b of s.blocks) d.append(renderBlock(b));
      deep.append(d);
    }
  }

  // The hover box and the dive panel.
  const hoverTitle = el("strong", {});
  const hoverText = el("p", {});
  const goIn = el("button", { type: "button", class: "go-in" }, "Go in →");
  const hoverBox = el("div", { class: "hovercard", role: "tooltip", id: "hovercard" }, hoverTitle, hoverText, goIn);
  hoverBox.hidden = true;

  const scrim = el("div", { class: "scrim" });
  scrim.hidden = true;
  const close = el("button", { type: "button", class: "close" }, "✕ Close");
  const diveTitle = el("h2", { id: "dive-title", tabindex: "-1" });
  const diveBody = el("div", { class: "dive-body" });
  const dive = el(
    "aside",
    { class: "dive", role: "dialog", "aria-modal": "true", "aria-labelledby": "dive-title" },
    el("div", { class: "dive-head" }, close, diveTitle),
    diveBody,
  );
  dive.hidden = true;

  const main = el("main", {}, header, legend, map, deep);
  root.append(nav, main, hoverBox, scrim, dive);

  // Arrows. Each edge runs between two node boxes, measured in the map's own coordinates.
  const edgeEls: { edge: Edge; path: SVGElement; text: SVGElement }[] = [];
  for (const edge of page.edges) {
    const path = svg("path", { class: "edge", "marker-end": "url(#arrow)" });
    edgeGroup.append(path);
    // Every edge has a text: an edge between stacked lanes names its lane even with no label.
    const text = svg("text", { class: "edge-label", "text-anchor": "middle", "dominant-baseline": "middle" });
    text.textContent = edge.label ?? "";
    edgeGroup.append(text);
    edgeEls.push({ edge, path, text });
  }

  function measure(id: string, origin: DOMRect): Box {
    const r = placed.get(id)!.button.getBoundingClientRect();
    const left = r.left - origin.left;
    const top = r.top - origin.top;
    return { left, top, right: left + r.width, bottom: top + r.height, cy: top + r.height / 2 };
  }

  // A diamond holds its label only when the label is at most half its width and half its height,
  // so each diamond's height follows its label's.
  function fitDiamonds(): void {
    for (const p of placed.values()) {
      if ((p.node.kind ?? "step") !== "decision") continue;
      const label = p.button.querySelector<HTMLElement>(".label");
      if (!label) continue;
      const pad = Math.ceil(label.offsetHeight / 2) + 10 + "px";
      if (p.button.style.paddingTop !== pad) {
        p.button.style.paddingTop = pad;
        p.button.style.paddingBottom = pad;
      }
    }
  }

  /** The first words of a lane's title, up to its first comma or colon. */
  function shortTitle(lane: Lane): string {
    return lane.title.split(/[,:]/)[0].trim();
  }

  function drawEdges(): void {
    const origin = map.getBoundingClientRect();
    edgeLayer.setAttribute("width", String(origin.width));
    edgeLayer.setAttribute("height", String(origin.height));
    edgeLayer.setAttribute("viewBox", "0 0 " + origin.width + " " + origin.height);
    const boxes = new Map<string, Box>([...placed.keys()].map((id) => [id, measure(id, origin)]));
    const laneBox = new Map<Lane, DOMRect>([...laneEls].map(([l, e]) => [l, e.getBoundingClientRect()]));
    const stacked = (la: Lane, lb: Lane): boolean => {
      const ra = laneBox.get(la)!;
      const rb = laneBox.get(lb)!;
      return la !== lb && !(ra.top < rb.bottom && rb.top < ra.bottom);
    };
    // Edges that go around what lies between them each get their own rail, the shortest nearest
    // the boxes, so no two rails of one lane that overlap share an x.
    type Around = { i: number; lo: number; hi: number; down: boolean; lane: Lane };
    const arounds: Around[] = [];
    const plain: number[] = [];
    edgeEls.forEach(({ edge }, i) => {
      const a = boxes.get(edge.from)!;
      const b = boxes.get(edge.to)!;
      const la = placed.get(edge.from)!.lane;
      const lb = placed.get(edge.to)!.lane;
      if (la !== lb) return;
      if (b.left >= a.right + 8 || b.right <= a.left - 8) return;
      const down = b.top >= a.bottom;
      const x = (Math.max(a.left, b.left) + Math.min(a.right, b.right)) / 2;
      const y1 = down ? a.bottom : a.top;
      const y2 = down ? b.top : b.bottom;
      const between = [...boxes.entries()].some(
        ([id, o]) =>
          id !== edge.from &&
          id !== edge.to &&
          o.left < x &&
          o.right > x &&
          o.top < Math.max(y1, y2) &&
          o.bottom > Math.min(y1, y2),
      );
      if (down && !between) plain.push(i);
      else arounds.push({ i, lo: Math.min(a.cy, b.cy), hi: Math.max(a.cy, b.cy), down, lane: la });
    });
    arounds.sort((p, q) => p.hi - p.lo - (q.hi - q.lo));
    const rail = new Map<number, number>();
    for (const e of arounds) {
      let k = 0;
      while (
        arounds.some(
          (o) => rail.get(o.i) === k && o.lane === e.lane && o.down === e.down && o.lo <= e.hi && e.lo <= o.hi,
        )
      )
        k++;
      rail.set(e.i, k);
    }
    // A label sits in the gap below a node; each gap holds one. The key is the node above the gap.
    const before = new Map<string, string>();
    for (const l of page.lanes) l.nodes.forEach((n, k) => k > 0 && before.set(n.id, l.nodes[k - 1].id));
    const gapTaken = new Set<string>();
    for (const { edge } of edgeEls) {
      if (stacked(placed.get(edge.from)!.lane, placed.get(edge.to)!.lane)) gapTaken.add(edge.from);
    }
    edgeEls.forEach(({ edge, path, text }, i) => {
      const a = boxes.get(edge.from)!;
      const b = boxes.get(edge.to)!;
      const la = placed.get(edge.from)!.lane;
      const lb = placed.get(edge.to)!.lane;
      let d: string;
      let mx: number;
      let my: number;
      let anchor = "middle";
      let words = edge.label ?? "";
      if (stacked(la, lb)) {
        // The other lane is above or below this one, often off screen: a short arrow out of the
        // node, and a label that names the lane it goes to.
        const below = laneBox.get(lb)!.top >= laneBox.get(la)!.bottom;
        const x = a.right - 14;
        d = "M" + x + "," + a.bottom + " L" + x + "," + (a.bottom + 22);
        mx = x - 8;
        my = a.bottom + 13;
        anchor = "end";
        words = (words ? words + " " : "") + (below ? "↓ " : "↑ ") + shortTitle(lb);
      } else if (la !== lb) {
        // Side by side: leave by the facing side.
        const rightward = b.left >= a.right;
        const x1 = rightward ? a.right : a.left;
        const x2 = rightward ? b.left : b.right;
        const dx = (x2 - x1) / 2;
        d = "M" + x1 + "," + a.cy + " C" + (x1 + dx) + "," + a.cy + " " + (x2 - dx) + "," + b.cy + " " + x2 + "," + b.cy;
        mx = (x1 + x2) / 2;
        my = (a.cy + b.cy) / 2;
      } else if (plain.includes(i)) {
        const x = (Math.max(a.left, b.left) + Math.min(a.right, b.right)) / 2;
        d = "M" + x + "," + a.bottom + " L" + x + "," + b.top;
        mx = x + 8;
        my = (a.bottom + b.top) / 2;
        anchor = "start";
      } else {
        // Around what lies between, on the edge's own rail: forward on the right, back on the left.
        const down = b.top >= a.bottom;
        const k = rail.get(i) ?? 0;
        const side = down
          ? Math.min(Math.max(a.right, b.right) + 10 + 10 * k, origin.width - 2)
          : Math.max(Math.min(a.left, b.left) - 10 - 10 * k, 2);
        const ax = down ? a.right : a.left;
        const bx = down ? b.right : b.left;
        d = "M" + ax + "," + a.cy + " H" + side + " V" + b.cy + " H" + bx;
        anchor = down ? "end" : "start";
        mx = side + (down ? -6 : 6);
        // The label sits in the gap above the box it reaches, else in the gap below the box it
        // leaves, else halfway along its rail.
        const above = down ? before.get(edge.to) : undefined;
        if (above !== undefined && !gapTaken.has(above)) {
          gapTaken.add(above);
          my = b.top - 13;
        } else if (down && !gapTaken.has(edge.from)) {
          gapTaken.add(edge.from);
          my = a.bottom + 13;
        } else {
          my = (a.cy + b.cy) / 2;
        }
      }
      path.setAttribute("d", d);
      if (text) {
        text.textContent = words;
        text.setAttribute("text-anchor", anchor);
        text.setAttribute("x", String(mx));
        text.setAttribute("y", String(my));
      }
    });
  }

  // Lighting: the active node's edges and neighbours are lit, the rest dimmed.
  function light(id: string | null): void {
    map.classList.toggle("focusing", id !== null);
    const near = new Set<string>(id ? [id] : []);
    for (const { edge, path, text } of edgeEls) {
      const on = id !== null && (edge.from === id || edge.to === id);
      if (on) {
        near.add(edge.from);
        near.add(edge.to);
      }
      path.classList.toggle("lit", on);
      path.setAttribute("marker-end", on ? "url(#arrow-lit)" : "url(#arrow)");
      text.classList.toggle("lit", on);
    }
    for (const [nid, p] of placed) p.button.classList.toggle("lit", near.has(nid));
  }

  function showHover(id: string): void {
    const p = placed.get(id)!;
    if (armed && armed !== id) placed.get(armed)?.button.removeAttribute("aria-describedby");
    armed = id;
    hoverTitle.textContent = "";
    hoverTitle.append(inline(p.node.hover.title ?? p.node.label));
    hoverText.textContent = "";
    hoverText.append(inline(p.node.hover.text));
    goIn.dataset.target = id;
    hoverBox.hidden = false;
    p.button.setAttribute("aria-describedby", "hovercard");
    const r = p.button.getBoundingClientRect();
    const w = hoverBox.offsetWidth;
    const h = hoverBox.offsetHeight;
    const vw = document.documentElement.clientWidth;
    const left = Math.max(8, Math.min(r.left + r.width / 2 - w / 2, vw - w - 8));
    const below = r.bottom + 8 + h <= window.innerHeight;
    hoverBox.style.left = left + "px";
    hoverBox.style.top = (below ? r.bottom + 8 : Math.max(8, r.top - h - 8)) + "px";
    light(id);
  }

  function hideHover(): void {
    window.clearTimeout(hoverTimer);
    if (armed) placed.get(armed)?.button.removeAttribute("aria-describedby");
    armed = null;
    hoverBox.hidden = true;
    light(open);
  }

  function renderCrumbs(): void {
    crumbs.textContent = "";
    crumbs.append(el("li", {}, el("a", { href: "../" }, "Explainers")));
    if (open) {
      const top = el("button", { type: "button", class: "crumb" }, page.title);
      top.addEventListener("click", () => closeDive());
      crumbs.append(el("li", {}, top));
      const p = placed.get(open)!;
      const here = el("li", { "aria-current": "page" }, p.lane.title + ": ");
      here.append(inline(p.node.label));
      crumbs.append(here);
    } else {
      crumbs.append(el("li", { "aria-current": "page" }, page.title));
    }
  }

  function renderDive(id: string | null): void {
    if (!id) {
      if (open) {
        dive.hidden = true;
        scrim.hidden = true;
        document.body.classList.remove("diving");
        const focusBack = opener ?? placed.get(open)?.button ?? null;
        open = null;
        opener = null;
        light(null);
        focusBack?.focus({ preventScroll: true });
      }
      renderCrumbs();
      return;
    }
    const p = placed.get(id);
    if (!p) return;
    hideHover();
    if (!open) {
      const active = document.activeElement;
      opener = active instanceof HTMLElement && active !== document.body ? active : p.button;
      if (opener === goIn) opener = p.button;
    }
    open = id;
    const kind = p.node.kind ?? "step";
    diveTitle.textContent = "";
    diveTitle.append(inline(p.node.hover.title ?? p.node.label));
    diveBody.textContent = "";
    diveBody.append(el("p", { class: "kind-tag kind-" + kind }, KIND_NAME[kind] + " · " + p.lane.title));
    diveBody.append(para(p.node.hover.text, "lead"));
    for (const b of p.node.dive ?? []) diveBody.append(renderBlock(b));
    const links = el("ul", { class: "links" });
    for (const e of page.edges) {
      if (e.from !== id && e.to !== id) continue;
      const other = e.from === id ? e.to : e.from;
      const o = placed.get(other)!;
      const b = el("button", { type: "button", class: "link" }, e.from === id ? "→ " : "← ");
      b.append(inline(o.node.label));
      if (e.label) b.append(el("span", { class: "edge-tag" }, " (" + e.label + ")"));
      b.addEventListener("click", () => go(other));
      links.append(el("li", {}, b));
    }
    if (links.childElementCount) {
      diveBody.append(el("h3", {}, "Connected"));
      diveBody.append(links);
    }
    scrim.hidden = false;
    dive.hidden = false;
    document.body.classList.add("diving");
    dive.scrollTop = 0;
    light(id);
    renderCrumbs();
    close.focus({ preventScroll: true });
  }

  function hashId(): string | null {
    const m = /^#n=(.+)$/.exec(location.hash);
    if (!m) return null;
    let id: string;
    try {
      id = decodeURIComponent(m[1]);
    } catch {
      return null; // a broken escape names no node
    }
    return placed.has(id) ? id : null;
  }

  /** How many dive entries this page pushed on the history since the map showed last. */
  function depth(): number {
    const state: unknown = history.state;
    if (state && typeof state === "object" && "depth" in state && typeof state.depth === "number") return state.depth;
    return 0;
  }

  function go(id: string): void {
    history.pushState({ n: id, depth: open ? depth() + 1 : 1 }, "", "#n=" + encodeURIComponent(id));
    renderDive(id);
  }

  // Close goes back to the map in one step, past every node the dive's links opened; the
  // browser's own Back still goes one node at a time.
  function closeDive(): void {
    if (!open) return;
    const steps = depth();
    if (steps > 0) {
      closing = true;
      history.go(-steps);
    } else {
      history.replaceState(null, "", location.pathname + location.search);
      renderDive(null);
    }
  }

  // Set while Close goes back through the history: the entry it lands on shows the map, even when
  // that entry holds a node's hash that came from outside, such as a typed address.
  let closing = false;
  window.addEventListener("popstate", () => {
    if (closing) {
      closing = false;
      if (hashId()) history.replaceState(null, "", location.pathname + location.search);
      renderDive(null);
      return;
    }
    renderDive(hashId());
  });

  // A fine pointer: hover shows the box, a click goes in. Touch: the first tap shows the box, a
  // second tap on the same node goes in. Keyboard: Enter goes in, Escape goes up.
  root.addEventListener(
    "pointerdown",
    (ev) => {
      lastPointer = ev.pointerType;
    },
    true,
  );
  for (const [id, p] of placed) {
    const b = p.button;
    b.addEventListener("pointerenter", (ev) => {
      if (ev.pointerType !== "mouse" || !finePointer.matches || open) return;
      window.clearTimeout(hoverTimer);
      hoverTimer = window.setTimeout(() => showHover(id), HOVER_DELAY_MS);
    });
    b.addEventListener("pointerleave", (ev) => {
      if (ev.pointerType !== "mouse") return;
      window.clearTimeout(hoverTimer);
      hoverTimer = window.setTimeout(() => {
        if (!hoverBox.matches(":hover") && armed === id) hideHover();
      }, HOVER_DELAY_MS);
    });
    b.addEventListener("focus", () => {
      if (!open && b.matches(":focus-visible")) showHover(id);
    });
    b.addEventListener("blur", (ev) => {
      if (ev.relatedTarget !== goIn && armed === id && !b.matches(":hover")) hideHover();
    });
    b.addEventListener("click", (ev) => {
      const keyboard = ev.detail === 0;
      const mouse = lastPointer === "mouse" && finePointer.matches;
      if (keyboard || mouse || armed === id) go(id);
      else showHover(id);
    });
  }
  hoverBox.addEventListener("pointerleave", (ev) => {
    if (ev.pointerType === "mouse") hideHover();
  });
  goIn.addEventListener("click", () => {
    const id = goIn.dataset.target;
    if (id) go(id);
  });
  // A tap outside a shown box closes it.
  document.addEventListener("pointerdown", (ev) => {
    if (armed === null || open) return;
    const t = ev.target as Node;
    if (hoverBox.contains(t) || [...placed.values()].some((p) => p.button.contains(t))) return;
    hideHover();
  });
  // The scrim takes the tap outside the panel, so the page under it never gets it.
  scrim.addEventListener("pointerdown", (ev) => ev.preventDefault());
  scrim.addEventListener("click", (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    closeDive();
  });
  close.addEventListener("click", () => closeDive());
  back.addEventListener("click", () => {
    if (open) closeDive();
    else location.href = "../";
  });
  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") {
      if (open) {
        ev.preventDefault();
        closeDive();
      } else if (armed) {
        ev.preventDefault();
        const b = placed.get(armed)?.button;
        hideHover();
        b?.focus();
      }
      return;
    }
    if (ev.key === "Tab" && open) {
      // Focus stays in the panel while it is open.
      const f = [...dive.querySelectorAll<HTMLElement>("button, a[href], summary")];
      if (!f.length) return;
      const first = f[0];
      const last = f[f.length - 1];
      if (!dive.contains(document.activeElement)) {
        ev.preventDefault();
        first.focus();
      } else if (ev.shiftKey && document.activeElement === first) {
        ev.preventDefault();
        last.focus();
      } else if (!ev.shiftKey && document.activeElement === last) {
        ev.preventDefault();
        first.focus();
      }
    }
  });

  // A diamond's padding changes the map's size, so it is set on a window resize, never inside the
  // observer: the observer then redraws the edges once.
  new ResizeObserver(() => drawEdges()).observe(map);
  window.addEventListener("resize", () => {
    if (armed) hideHover();
    fitDiamonds();
  });
  fitDiamonds();
  drawEdges();
  const start = hashId();
  if (start) {
    history.replaceState(null, "", location.pathname + location.search);
    go(start);
  } else {
    renderCrumbs();
  }
}

const data = document.getElementById("page-data");
const host = document.getElementById("app");
if (data && host) mount(JSON.parse(data.textContent ?? "{}") as Page, host);
