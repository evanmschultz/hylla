import { mountBoard } from "./board.js";
import { SSE_EVENT_TYPES, parseBoardData, parseGraphData, parseNodeTouch } from "./types.js";
import type { GraphData, GraphHandlers, SseEventType } from "./types.js";

type ViewName = "board" | "graph";

const root = document.getElementById("app");
if (root === null) throw new Error("#app missing from index.html");

// -- shell --------------------------------------------------------------------

const header = document.createElement("header");
header.className = "top";

const title = document.createElement("h1");
title.textContent = "cascade";

const views = document.createElement("div");
views.className = "views";
views.setAttribute("role", "tablist");

const link = document.createElement("span");
link.className = "link";
link.title = "event stream";
link.textContent = "●";
link.dataset["state"] = "down";

header.append(title, views, link);

const boardHost = document.createElement("main");
boardHost.className = "view view-board";

const graphHost = document.createElement("main");
graphHost.className = "view view-graph";
graphHost.hidden = true;

root.append(header, boardHost, graphHost);

const board = mountBoard(boardHost);

let current: ViewName = "board";
const tabs = new Map<ViewName, HTMLButtonElement>();

function setView(next: ViewName): void {
  current = next;
  boardHost.hidden = next !== "board";
  graphHost.hidden = next !== "graph";
  for (const [name, tab] of tabs) {
    tab.classList.toggle("view-on", name === current);
    tab.setAttribute("aria-selected", name === current ? "true" : "false");
  }
  if (next === "graph") ensureGraph();
}

for (const name of ["board", "graph"] as const) {
  const tab = document.createElement("button");
  tab.type = "button";
  tab.className = "view-tab";
  tab.textContent = name;
  tab.setAttribute("role", "tab");
  tab.addEventListener("click", () => {
    setView(name);
  });
  tabs.set(name, tab);
  views.append(tab);
}

// -- graph seam ---------------------------------------------------------------
// The renderer plugs in here; this module never imports it, so its dependencies
// stay out of the shell's module graph.

let graph: GraphHandlers | null = null;
let graphMounted = false;
let lastGraph: GraphData | null = null;

const graphPlaceholder = document.createElement("p");
graphPlaceholder.className = "empty";
graphPlaceholder.textContent = "graph renderer not loaded";
graphHost.append(graphPlaceholder);

function ensureGraph(): void {
  if (graph === null) return;
  if (!graphMounted) {
    graphPlaceholder.remove();
    graph.mount(graphHost);
    graphMounted = true;
  }
  if (lastGraph !== null) graph.update(lastGraph);
  else void loadGraph();
  graph.resize?.();
}

export function registerGraph(handlers: GraphHandlers): void {
  graph = handlers;
  if (current === "graph") ensureGraph();
}

window.registerGraph = registerGraph;
// graph.ts decides WHICH gesture means "take me to the node" — it owns the canvas and the hit
// test. It calls this only for that gesture, so this seam opens the panel and nothing else.
window.openCascadeNode = (cascade: string, id: string): void => {
  board.openNode(cascade, id);
};

// -- the second tap the platform swallows -------------------------------------
// MEASURED on a touch context at 390px: tap one emits pointerdown/touchstart/pointerup/
// touchend/mousedown/mouseup/CLICK, and tap two emits everything EXCEPT the click — the
// browser suppresses the second synthesized click as double-tap handling. So any
// double-CLICK detector, however written, is unreachable by finger, and the renderer's
// second-gesture branch can only ever be entered with a mouse.
//
// Second tap over long-press: it is the same gesture as the desktop double-click, so one
// mental model covers both, and long-press is already spoken for by text selection and the
// platform context menu.
//
// This re-emits the missing click and decides nothing else: WHICH node was tapped and what a
// second gesture means both stay with the renderer, which owns the canvas and the hit test.

const SECOND_TAP_MS = 300;
/** A finger lands a few pixels off on the way back down; a drag is not a tap. */
const SECOND_TAP_PX = 32;
let lastTap: { x: number; y: number; at: number } | null = null;

graphHost.addEventListener(
  "touchend",
  (ev: TouchEvent) => {
    const canvas = ev.target;
    if (!(canvas instanceof HTMLCanvasElement)) return;
    const touch = ev.changedTouches[0];
    if (touch === undefined) return;
    const now = Date.now();
    const prev = lastTap;
    lastTap = { x: touch.clientX, y: touch.clientY, at: now };
    if (prev === null || now - prev.at > SECOND_TAP_MS) return;
    if (Math.hypot(touch.clientX - prev.x, touch.clientY - prev.y) > SECOND_TAP_PX) return;
    lastTap = null;
    canvas.dispatchEvent(
      new MouseEvent("click", {
        clientX: touch.clientX,
        clientY: touch.clientY,
        bubbles: true,
        cancelable: true,
        view: window,
      }),
    );
  },
  // CAPTURE, because the renderer's own gesture handling calls stopPropagation on touch events
  // and a bubble-phase listener on this host is never reached — measured: zero touchend here
  // until the phase changed.
  { capture: true, passive: true },
);

window.addEventListener("resize", () => {
  if (current === "graph") graph?.resize?.();
});

// -- data ---------------------------------------------------------------------

async function loadBoard(): Promise<void> {
  try {
    const res = await fetch("/api/board");
    const body: unknown = await res.json();
    const parsed = parseBoardData(body);
    if (parsed !== null) board.update(parsed);
  } catch {
    link.dataset["state"] = "down";
  }
}

async function loadGraph(): Promise<void> {
  try {
    const res = await fetch("/api/graph");
    const body: unknown = await res.json();
    const parsed = parseGraphData(body);
    if (parsed === null) return;
    lastGraph = parsed;
    if (graph !== null && graphMounted) graph.update(parsed);
  } catch {
    link.dataset["state"] = "down";
  }
}

// -- one stream, every event type ---------------------------------------------
// Browsers cap SSE at six connections per origin, so a second stream is a bug.

function payloadOf(ev: MessageEvent): unknown {
  const raw: unknown = ev.data;
  if (typeof raw !== "string" || raw === "") return null;
  try {
    return JSON.parse(raw) as unknown;
  } catch {
    return null;
  }
}

function dispatch(type: SseEventType, payload: unknown): void {
  link.dataset["state"] = "up";
  switch (type) {
    case "board": {
      const parsed = parseBoardData(payload);
      if (parsed !== null) board.update(parsed);
      break;
    }
    case "graph": {
      const parsed = parseGraphData(payload);
      if (parsed === null) break;
      lastGraph = parsed;
      if (graph !== null && graphMounted) graph.update(parsed);
      break;
    }
    case "node": {
      const touch = parseNodeTouch(payload);
      if (touch !== null) board.refreshIfOpen(touch.cascade, touch.id);
      void loadBoard();
      break;
    }
    case "ping":
      break;
  }
}

const stream = new EventSource("/api/events");
stream.addEventListener("open", () => {
  link.dataset["state"] = "up";
});
stream.addEventListener("error", () => {
  link.dataset["state"] = "down";
});
for (const type of SSE_EVENT_TYPES) {
  stream.addEventListener(type, (ev: Event) => {
    if (ev instanceof MessageEvent) dispatch(type, payloadOf(ev));
  });
}

setView("board");
void loadBoard();
