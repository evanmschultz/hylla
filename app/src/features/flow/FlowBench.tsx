/**
 * The flow surface's bench: a dev-only page, `graph.html?flowbench=<boxes>x<levels>`,
 * that builds a seeded graph, lays it out on the worker and draws it, so a
 * person or an agent can look at the surface in a browser. Linked from no
 * menu. A first click lights the box's chain and dims the rest; a second
 * click on it, or P, pins it; Esc unpins it, and Esc again or a click on the
 * background clears both.
 *
 * More of the query shapes the graph and the view: `dir=down`, `blocks=<n>`
 * separate chains, `waits=<n>` for a wait edge from one box in n,
 * `titles=long`, `select=<box>` and `pin=<box>` by box number. The status
 * line says the layout's time on the worker and the time from its reply to
 * the first frame; `measure=1` adds the spatial index's build time on the
 * worker, and what the same build would cost the page.
 */
import {
  type ReactElement,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { type BenchGraph, type BenchOptions, benchGraph } from "./benchGraph";
import { FlowSurface } from "./FlowSurface";
import { edgeNotes, edgeNotesText } from "./flowDraw";
import {
  buildFlowIndex,
  type FlowIndexParts,
  type FlowLayout,
} from "./flowIndex";
import { blockLabelFor, pageRem } from "./flowView";
import { createLevelLayoutClient } from "./layout/levelLayoutClient";

const DEFAULT_SIZE = { count: 2000, levels: 30 };
/** A block header's room across the flow, in layout units. */
const BLOCK_HEADER = 28;

/** Block b's header text. */
const chainHeader = (b: number) => `Chain ${b + 1}`;
const MAX_BOXES = 200_000;

/** "5000x40" as 5000 boxes over 40 levels; the default for anything else. */
function parseBenchSize(text: string | null): {
  count: number;
  levels: number;
} {
  const m = /^(\d+)x(\d+)$/.exec(text ?? "");
  if (m === null) return DEFAULT_SIZE;
  const count = Math.min(MAX_BOXES, Math.max(1, Number(m[1])));
  return { count, levels: Math.min(count, Math.max(1, Number(m[2]))) };
}

/** The bench's query: graph shape, direction and the box shown chosen or pinned. */
export function parseBenchQuery(search: string): {
  count: number;
  levels: number;
  direction: "RIGHT" | "DOWN";
  options: BenchOptions;
  select: string | null;
  pin: string | null;
  measure: boolean;
} {
  const q = new URLSearchParams(search);
  const { count, levels } = parseBenchSize(q.get("flowbench"));
  const whole = (name: string) => {
    const m = /^\d+$/.exec(q.get(name) ?? "");
    return m === null ? undefined : Number(m[0]);
  };
  const box = (name: string) => {
    const i = whole(name);
    return i === undefined || i >= count ? null : `n${i}`;
  };
  const blocks = whole("blocks");
  const waits = whole("waits");
  return {
    count,
    levels,
    direction: q.get("dir")?.toLowerCase() === "down" ? "DOWN" : "RIGHT",
    options: {
      ...(blocks !== undefined && blocks > 0 ? { blocks } : {}),
      ...(waits !== undefined && waits > 0 ? { waitEvery: waits } : {}),
      ...(q.get("titles") === "long" ? { longTitles: true } : {}),
    },
    select: box("select"),
    pin: box("pin"),
    measure: q.get("measure") === "1",
  };
}

/** The level edges out of each box, one way: CSR, built once per graph. */
interface Adjacency {
  readonly start: Int32Array;
  readonly edges: Int32Array;
}

function adjacency(bench: BenchGraph, from: Int32Array): Adjacency {
  const n = bench.nodes.length;
  const start = new Int32Array(n + 1);
  for (let e = 0; e < from.length; e += 1) {
    if (bench.edges[e].kind !== "wait") start[from[e] + 1] += 1;
  }
  for (let i = 0; i < n; i += 1) start[i + 1] += start[i];
  const fill = start.slice(0, n);
  const edges = new Int32Array(start[n]);
  for (let e = 0; e < from.length; e += 1) {
    if (bench.edges[e].kind !== "wait") edges[fill[from[e]]++] = e;
  }
  return { start, edges };
}

/** The chain through a box: every box and edge above and below it. */
export function chainOf(
  bench: BenchGraph,
  down: Adjacency,
  up: Adjacency,
  start: number,
) {
  const nodes = new Set<number>([start]);
  const edges = new Set<number>();
  const walk = (out: Adjacency, to: Int32Array) => {
    const queue = [start];
    const seen = new Set<number>([start]);
    while (queue.length > 0) {
      const at = queue.pop() as number;
      for (let j = out.start[at]; j < out.start[at + 1]; j += 1) {
        const e = out.edges[j];
        edges.add(e);
        if (!seen.has(to[e])) {
          seen.add(to[e]);
          nodes.add(to[e]);
          queue.push(to[e]);
        }
      }
    }
  };
  walk(down, bench.lower);
  walk(up, bench.upper);
  return {
    nodes: new Set([...nodes].map((i) => bench.nodes[i].id)),
    edges: new Set([...edges].map((e) => bench.edges[e].id)),
  };
}

/** Both ways of the bench's level edges, for chainOf. */
export function benchAdjacency(bench: BenchGraph): {
  down: Adjacency;
  up: Adjacency;
} {
  return {
    down: adjacency(bench, bench.upper),
    up: adjacency(bench, bench.lower),
  };
}

type Laid =
  | { readonly state: "busy" }
  | { readonly state: "error"; readonly message: string }
  | {
      readonly state: "ready";
      readonly bench: BenchGraph;
      readonly layout: FlowLayout;
      readonly index: FlowIndexParts | undefined;
      readonly ms: number;
      readonly indexMs: number | undefined;
      /** When the page got the layout, by performance.now(). */
      readonly at: number;
    };

export default function FlowBench(): ReactElement {
  const [query] = useState(() => parseBenchQuery(window.location.search));
  const { count, levels, options, measure } = query;
  const [direction, setDirection] = useState<"RIGHT" | "DOWN">(query.direction);
  const [laid, setLaid] = useState<Laid>({ state: "busy" });
  const [selected, setSelected] = useState<string | null>(
    query.pin ?? query.select,
  );
  const [pinned, setPinned] = useState<string | null>(query.pin);
  const [said, setSaid] = useState("");
  const [times, setTimes] = useState("");
  const timed = useRef<Laid | null>(null);
  // What holds the surface: its page role is the surface's own.
  const holderRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const client = createLevelLayoutClient();
    const bench = benchGraph(count, levels, options);
    // Every chain may be its own block: the widest header is the last one's,
    // at the size the surface's page role draws it, read once per layout.
    const remPx =
      Number.parseFloat(
        window.getComputedStyle(document.documentElement).fontSize,
      ) || 16;
    const holder = holderRef.current;
    const blockLabel = blockLabelFor(
      [chainHeader(count)],
      remPx,
      holder === null
        ? undefined
        : pageRem(
            window.getComputedStyle(holder).getPropertyValue("--fs-page"),
            remPx,
          ),
    );
    setLaid({ state: "busy" });
    client
      .layout(
        bench.graph,
        { direction, blockHeader: BLOCK_HEADER, blockLabel },
        { index: true },
      )
      .then(({ result, ms, index, indexMs }) =>
        setLaid({
          state: "ready",
          bench,
          layout: result,
          index,
          ms,
          indexMs,
          at: performance.now(),
        }),
      )
      .catch((error: unknown) => {
        if (error instanceof DOMException && error.name === "AbortError")
          return;
        setLaid({ state: "error", message: String(error) });
      });
    return () => client.dispose();
  }, [count, levels, options, direction]);

  // The first frame after a layout lands: the timer runs once that frame is drawn.
  useLayoutEffect(() => {
    if (laid.state !== "ready" || timed.current === laid) return;
    timed.current = laid;
    requestAnimationFrame(() =>
      setTimeout(() => {
        const paint = performance.now() - laid.at;
        let text = `first frame ${Math.round(paint)} ms`;
        if (measure) {
          const start = performance.now();
          buildFlowIndex(laid.layout, laid.bench.width, laid.bench.height);
          text += ` · index ${Math.round(laid.indexMs ?? 0)} ms on the worker, ${Math.round(performance.now() - start)} ms on the page`;
        }
        setTimes(text);
      }, 0),
    );
  }, [laid, measure]);

  const focus = pinned ?? selected;
  const links = useMemo(
    () => (laid.state === "ready" ? benchAdjacency(laid.bench) : null),
    [laid],
  );
  const chain = useMemo(() => {
    if (laid.state !== "ready" || links === null || focus === null) {
      return null;
    }
    const i = Number(focus.slice(1));
    return laid.bench.nodes[i]?.id === focus
      ? chainOf(laid.bench, links.down, links.up, i)
      : null;
  }, [laid, links, focus]);
  const notes =
    laid.state === "ready" ? edgeNotesText(edgeNotes(laid.layout)) : "";
  const headers = useMemo(
    () =>
      laid.state === "ready"
        ? Array.from({ length: laid.layout.blockStart.length - 1 }, (_, b) =>
            chainHeader(b),
          )
        : [],
    [laid],
  );

  const toggleTheme = () => {
    const root = document.documentElement;
    const dark = !root.classList.contains("dark");
    root.classList.toggle("dark", dark);
    root.style.colorScheme = dark ? "dark" : "light";
  };

  return (
    <div className="flex h-dvh flex-col bg-background text-foreground">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b px-4 py-2 text-body">
        <h1 className="font-bold">Flow bench</h1>
        <span className="text-muted-foreground" role="status">
          {laid.state === "ready"
            ? `${count} boxes · ${laid.layout.levels} levels · layout ${Math.round(laid.ms)} ms${times === "" ? "" : ` · ${times}`}${notes === "" ? "" : ` · ${notes}`}`
            : laid.state === "error"
              ? laid.message
              : "Laying out…"}
          {said === "" ? "" : ` · ${said}`}
        </span>
        <span className="flex-1" />
        <button
          type="button"
          className="rounded-md border px-3 py-1"
          onClick={() =>
            setDirection((d) => (d === "RIGHT" ? "DOWN" : "RIGHT"))
          }
        >
          {direction === "RIGHT" ? "Left to right" : "Top to bottom"}
        </button>
        <button
          type="button"
          className="rounded-md border px-3 py-1"
          onClick={toggleTheme}
        >
          Switch light and dark
        </button>
      </div>
      <div ref={holderRef} className="min-h-0 flex-1">
        {laid.state === "ready" && (
          <FlowSurface
            layout={laid.layout}
            index={laid.index}
            boxWidth={laid.bench.width}
            boxHeight={laid.bench.height}
            nodes={laid.bench.nodes}
            edges={laid.bench.edges}
            blockHeaders={headers}
            lit={chain?.nodes ?? null}
            litEdges={chain?.edges ?? null}
            dimmed={chain !== null}
            selected={selected}
            pinned={pinned}
            label="Flow bench"
            onNodeClick={(id) => {
              if (selected === id) setPinned((p) => (p === id ? null : id));
              else {
                setSelected(id);
                if (pinned !== null && pinned !== id) setPinned(null);
              }
              setSaid(`clicked ${id}`);
            }}
            onNodeDoubleClick={(id) => setSaid(`double click ${id}`)}
            onNodePin={(id) => {
              setSelected(id);
              setPinned((p) => (p === id ? null : id));
              setSaid(`pin ${id}`);
            }}
            onUnpin={() => {
              setPinned(null);
              setSaid("unpinned");
            }}
            onClearSelection={() => {
              setSelected(null);
              setPinned(null);
              setSaid("");
            }}
            onBackgroundClick={() => {
              setSelected(null);
              setPinned(null);
              setSaid("");
            }}
          />
        )}
      </div>
    </div>
  );
}
