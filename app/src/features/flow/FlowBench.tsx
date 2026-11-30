/**
 * The flow surface's bench: a dev-only page, `graph.html?flowbench=<boxes>x<levels>`,
 * that builds a seeded graph, lays it out on the worker and draws it, so a
 * person or an agent can look at the surface in a browser. Linked from no
 * menu. A first click lights the box's chain and dims the rest; a second
 * click on it pins it; a click on the background clears both.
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
import {
  buildFlowIndex,
  type FlowIndexParts,
  type FlowLayout,
} from "./flowIndex";
import { createLevelLayoutClient } from "./layout/levelLayoutClient";

const DEFAULT_SIZE = { count: 2000, levels: 30 };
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

/** The chain through a box: every box and edge above and below it. */
function chainOf(bench: BenchGraph, start: number) {
  const nodes = new Set<number>([start]);
  const edges = new Set<number>();
  const walk = (from: Int32Array, to: Int32Array) => {
    const queue = [start];
    const seen = new Set<number>([start]);
    while (queue.length > 0) {
      const at = queue.pop() as number;
      for (let e = 0; e < from.length; e += 1) {
        if (from[e] !== at || bench.edges[e].kind === "wait") continue;
        edges.add(e);
        if (!seen.has(to[e])) {
          seen.add(to[e]);
          nodes.add(to[e]);
          queue.push(to[e]);
        }
      }
    }
  };
  walk(bench.upper, bench.lower);
  walk(bench.lower, bench.upper);
  return {
    nodes: new Set([...nodes].map((i) => bench.nodes[i].id)),
    edges: new Set([...edges].map((e) => bench.edges[e].id)),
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

  useEffect(() => {
    const client = createLevelLayoutClient();
    const bench = benchGraph(count, levels, options);
    setLaid({ state: "busy" });
    client
      .layout(bench.graph, { direction, blockHeader: 28 }, { index: true })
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
  const chain = useMemo(() => {
    if (laid.state !== "ready" || focus === null) return null;
    const i = laid.bench.nodes.findIndex((n) => n.id === focus);
    return i < 0 ? null : chainOf(laid.bench, i);
  }, [laid, focus]);
  const headers = useMemo(
    () =>
      laid.state === "ready"
        ? Array.from(
            { length: laid.layout.blockStart.length - 1 },
            (_, b) => `Chain ${b + 1}`,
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
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b px-4 py-2 text-sm">
        <h1 className="font-semibold">Flow bench</h1>
        <span className="text-muted-foreground" role="status">
          {laid.state === "ready"
            ? `${count} boxes · ${laid.layout.levels} levels · layout ${Math.round(laid.ms)} ms${times === "" ? "" : ` · ${times}`}`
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
      <div className="min-h-0 flex-1">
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
