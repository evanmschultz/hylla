/**
 * The flow surface's bench: a dev-only page, `graph.html?flowbench=<boxes>x<levels>`,
 * that builds a seeded graph, lays it out on the worker and draws it, so a
 * person or an agent can look at the surface in a browser. Linked from no
 * menu. A first click lights the box's chain and dims the rest; a second
 * click on it pins it; a click on the background clears both.
 */
import { type ReactElement, useEffect, useMemo, useState } from "react";
import { type BenchGraph, benchGraph } from "./benchGraph";
import { FlowSurface } from "./FlowSurface";
import type { FlowLayout } from "./flowIndex";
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
      readonly ms: number;
    };

export default function FlowBench(): ReactElement {
  const { count, levels } = parseBenchSize(
    new URLSearchParams(window.location.search).get("flowbench"),
  );
  const [direction, setDirection] = useState<"RIGHT" | "DOWN">("RIGHT");
  const [laid, setLaid] = useState<Laid>({ state: "busy" });
  const [selected, setSelected] = useState<string | null>(null);
  const [pinned, setPinned] = useState<string | null>(null);
  const [said, setSaid] = useState("");

  useEffect(() => {
    const client = createLevelLayoutClient();
    const bench = benchGraph(count, levels);
    setLaid({ state: "busy" });
    client
      .layout(bench.graph, { direction, blockHeader: 28 })
      .then(({ result, ms }) =>
        setLaid({ state: "ready", bench, layout: result, ms }),
      )
      .catch((error: unknown) => {
        if (error instanceof DOMException && error.name === "AbortError")
          return;
        setLaid({ state: "error", message: String(error) });
      });
    return () => client.dispose();
  }, [count, levels, direction]);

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
      <div className="flex items-center gap-3 border-b px-4 py-2 text-sm">
        <h1 className="font-semibold">Flow bench</h1>
        <span className="text-muted-foreground" role="status">
          {laid.state === "ready"
            ? `${count} boxes · ${laid.layout.levels} levels · layout ${Math.round(laid.ms)} ms`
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
