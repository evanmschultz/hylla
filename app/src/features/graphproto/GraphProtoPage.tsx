/**
 * The graph prototype (DL-523): the planning board as a lineage Flow (or a
 * force Graph), and this repository's code as a force Graph, on the app's own
 * graph code and themes.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/ui/kbd";
import { Spinner } from "@/components/ui/spinner";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { cn } from "@/lib/utils";
import { useTheme } from "@/modules/theme";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  type Chain,
  chainCounts,
  chainMembers,
  type Depth,
  dependencyLevels,
  walkChain,
} from "./chain";
import type { BoardNode } from "./compact";
import { FLOW_ENGINES, type FlowResult } from "./flowLayout";
import {
  BOX_H,
  BOX_W,
  type Lit,
  type Mode,
  type NodeFace,
  ProtoCanvas,
  type ProtoCanvasHandle,
} from "./ProtoCanvas";
import {
  type BoardData,
  boardName,
  type CodeData,
  type LeftOut,
  loadBoard,
  loadCode,
} from "./protoData";
import { SidePanel } from "./SidePanel";
import {
  type Hue,
  hueAt,
  type ProtoColors,
  useProtoColors,
} from "./themeColors";

type Tab = "board" | "code";

export interface Choice {
  node: string;
  option: string;
  at: string;
}

const CHOICES_KEY = "hylla-graphproto-choices";

function readChoices(): Choice[] {
  try {
    const raw = window.localStorage.getItem(CHOICES_KEY);
    return raw === null ? [] : (JSON.parse(raw) as Choice[]);
  } catch {
    return [];
  }
}

/** A decision's colour says where it stands, the one thing a planner scans for. */
const STATUS: readonly { key: string; label: string; hue: Hue }[] = [
  { key: "needs", label: "Needs you", hue: "red" },
  { key: "open", label: "Open", hue: "blue" },
  { key: "answered", label: "Answered", hue: "green" },
];

function statusOf(n: BoardNode): (typeof STATUS)[number] {
  return n.needs_you ? STATUS[0] : n.answered ? STATUS[2] : STATUS[1];
}

/** Code kinds in the order they take palette slots. */
const CODE_KINDS = [
  "function",
  "type",
  "file",
  "value",
  "constant",
  "module",
  "unresolved",
] as const;
const CODE_KIND_LABEL: Record<string, string> = {
  function: "Function",
  type: "Type",
  file: "File",
  value: "Value",
  constant: "Constant",
  module: "Module",
  unresolved: "Not resolved",
};

function useLoaded<T>(
  load: (signal: AbortSignal) => Promise<T>,
  on: boolean,
): { data: T | null; error: string | null } {
  const [state, setState] = useState<{ data: T | null; error: string | null }>({
    data: null,
    error: null,
  });
  const started = useRef(false);
  useEffect(() => {
    if (!on || started.current) return;
    started.current = true;
    const ac = new AbortController();
    load(ac.signal).then(
      (data) => setState({ data, error: null }),
      (e: unknown) => {
        if (ac.signal.aborted) return;
        setState({
          data: null,
          error: e instanceof Error ? e.message : String(e),
        });
      },
    );
    return () => {
      ac.abort();
      started.current = false;
    };
  }, [load, on]);
  return state;
}

export function GraphProtoPage() {
  const [tab, setTab] = useState<Tab>("board");
  const board = useLoaded(loadBoard, true);
  const code = useLoaded(loadCode, tab === "code");
  const colors = useProtoColors();
  const { resolvedMode, setMode } = useTheme();

  return (
    <div className="flex h-dvh flex-col bg-background text-foreground">
      <header className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-border px-4 py-2">
        <h1 className="text-base font-semibold">Graph prototype</h1>
        <ToggleGroup
          type="single"
          variant="outline"
          value={tab}
          onValueChange={(v) => {
            if (v === "board" || v === "code") setTab(v);
          }}
          aria-label="Which graph"
        >
          <ToggleGroupItem value="board">Board</ToggleGroupItem>
          <ToggleGroupItem value="code">Code</ToggleGroupItem>
        </ToggleGroup>
        <div className="ml-auto flex items-center gap-2">
          <span className="text-sm text-muted-foreground" id="gp-theme-label">
            Theme
          </span>
          <ToggleGroup
            type="single"
            variant="outline"
            size="sm"
            value={resolvedMode}
            onValueChange={(v) => {
              if (v === "light" || v === "dark") setMode(v);
            }}
            aria-labelledby="gp-theme-label"
          >
            <ToggleGroupItem value="light">Light</ToggleGroupItem>
            <ToggleGroupItem value="dark">Dark</ToggleGroupItem>
          </ToggleGroup>
        </div>
      </header>
      {tab === "board" ? (
        <Loaded state={board} what="the board">
          {(data) => <BoardView data={data} colors={colors} />}
        </Loaded>
      ) : (
        <Loaded state={code} what="the code graph">
          {(data) => <CodeView data={data} colors={colors} />}
        </Loaded>
      )}
    </div>
  );
}

function Loaded<T>({
  state,
  what,
  children,
}: {
  state: { data: T | null; error: string | null };
  what: string;
  children: (data: T) => React.ReactNode;
}) {
  if (state.error !== null)
    return (
      <div className="p-6">
        <Alert variant="destructive" data-tone="error" className="max-w-xl">
          <AlertTitle>Could not load {what}</AlertTitle>
          <AlertDescription>{state.error}</AlertDescription>
        </Alert>
      </div>
    );
  if (state.data === null)
    return (
      <div
        className="flex flex-1 items-center justify-center gap-3"
        role="status"
      >
        <Spinner className="size-5" />
        <span>Loading {what}…</span>
      </div>
    );
  return <>{children(state.data)}</>;
}

function BoardView({ data, colors }: { data: BoardData; colors: ProtoColors }) {
  const [mode, setMode] = useState<Mode>("flow");
  const [engineId, setEngineId] = useState("hand");
  const [flow, setFlow] = useState<FlowResult | null>(null);
  const [flowError, setFlowError] = useState<string | null>(null);
  const engine = FLOW_ENGINES.find((e) => e.id === engineId) ?? FLOW_ENGINES[0];
  const [choices, setChoices] = useState<Choice[]>(readChoices);

  useEffect(() => {
    if (engine.engine === null) return;
    let alive = true;
    const nodes = data.graph
      .nodes()
      .map((id) => ({ id, width: BOX_W, height: BOX_H }));
    const edges: { from: string; to: string }[] = [];
    data.graph.forEachEdge((_e, _a, from, to) => edges.push({ from, to }));
    engine.engine.run({ nodes, edges }).then(
      (r) => {
        if (alive) {
          setFlow(r);
          setFlowError(null);
        }
      },
      (e: unknown) => {
        if (alive) setFlowError(e instanceof Error ? e.message : String(e));
      },
    );
    return () => {
      alive = false;
    };
  }, [data, engine]);

  const face = useCallback(
    (id: string): NodeFace => {
      const n = data.node.get(id);
      if (n === undefined)
        return { title: id, tag: null, hue: null, flag: null };
      const name = boardName(n);
      return {
        title: n.ident === null ? name : name.slice(n.ident.length + 3),
        tag: n.ident,
        hue: statusOf(n).hue,
        flag: null,
      };
    },
    [data],
  );

  const levels = useMemo(() => {
    if (mode === "flow" && flow !== null) {
      const max = Math.max(0, ...flow.column.values());
      // Decisions linked to nothing sit in their own block; the keys reach it last.
      return new Map(
        [...flow.column].map(([id, c]) => [id, c < 0 ? max + 1 : c]),
      );
    }
    return dependencyLevels(data.graph);
  }, [data, flow, mode]);

  const record = (node: string, option: string) => {
    const next = [...choices, { node, option, at: new Date().toISOString() }];
    setChoices(next);
    try {
      window.localStorage.setItem(CHOICES_KEY, JSON.stringify(next));
    } catch {
      // Kept on screen for this visit; the note under Choose says where it lives.
    }
  };

  const legend = STATUS.map((s) => ({
    label: s.label,
    hue: s.hue as Hue | null,
    count: [...data.node.values()].filter((n) => statusOf(n).key === s.key)
      .length,
  }));

  return (
    <GraphStage
      what="Board"
      graph={data}
      look="boxes"
      mode={mode}
      flow={mode === "flow" ? flow : null}
      colors={colors}
      face={face}
      levels={levels}
      legend={legend}
      leftOut={data.leftOut}
      sourceNote={`Decisions from ${data.source.split("/").slice(-1)[0]} · lines are "shapes"`}
      choices={choices}
      onChoose={record}
      toolbar={
        <>
          <Field label="View" id="gp-view">
            <ToggleGroup
              type="single"
              variant="outline"
              size="sm"
              value={mode}
              onValueChange={(v) => {
                if (v === "flow" || v === "graph") setMode(v);
              }}
              aria-labelledby="gp-view"
            >
              <ToggleGroupItem value="flow">Flow</ToggleGroupItem>
              <ToggleGroupItem value="graph">Graph</ToggleGroupItem>
            </ToggleGroup>
          </Field>
          {mode === "flow" ? (
            <Field label="Layout" id="gp-layout">
              <ToggleGroup
                type="single"
                variant="outline"
                size="sm"
                value={engineId}
                onValueChange={(v) => {
                  if (v !== "") setEngineId(v);
                }}
                aria-labelledby="gp-layout"
              >
                {FLOW_ENGINES.map((e) => (
                  <ToggleGroupItem
                    key={e.id}
                    value={e.id}
                    disabled={e.engine === null}
                    aria-describedby={
                      e.unavailable === null ? undefined : `gp-why-${e.id}`
                    }
                  >
                    {e.label}
                  </ToggleGroupItem>
                ))}
              </ToggleGroup>
              {FLOW_ENGINES.filter((e) => e.unavailable !== null).map((e) => (
                <span
                  key={e.id}
                  id={`gp-why-${e.id}`}
                  className="text-xs text-muted-foreground"
                >
                  {e.label}: {e.unavailable}
                </span>
              ))}
            </Field>
          ) : null}
          {flowError !== null ? (
            <span
              role="alert"
              data-tone="error"
              className="text-sm text-destructive"
            >
              Layout failed: {flowError}
            </span>
          ) : null}
        </>
      }
    />
  );
}

function CodeView({ data, colors }: { data: CodeData; colors: ProtoColors }) {
  const kindHue = useMemo(() => {
    const m = new Map<string, Hue | null>();
    CODE_KINDS.forEach((k, i) => {
      m.set(k, k === "unresolved" ? null : hueAt(i));
    });
    return m;
  }, []);
  const face = useCallback(
    (id: string): NodeFace => {
      const kind = data.graph.getNodeAttribute(id, "kind");
      return {
        title: data.graph.getNodeAttribute(id, "label"),
        tag: null,
        hue: kindHue.get(kind) ?? null,
        flag: null,
      };
    },
    [data, kindHue],
  );
  const clusters = useMemo(() => {
    const index = new Map<string, number>();
    for (const a of data.area.values())
      if (!index.has(a)) index.set(a, index.size);
    return index;
  }, [data]);
  const cluster = useCallback(
    // An unresolved name belongs to no area; pulling them all to one spot would
    // make the knot this view exists to avoid.
    (id: string) => {
      const area = data.area.get(id) ?? "unresolved";
      return area === "unresolved" ? undefined : clusters.get(area);
    },
    [clusters, data],
  );
  const levels = useMemo(() => dependencyLevels(data.graph), [data]);
  const legend = CODE_KINDS.map((k) => ({
    label: CODE_KIND_LABEL[k],
    hue: kindHue.get(k) ?? null,
    count: data.graph.filterNodes((_n, a) => a.kind === k).length,
  }));
  return (
    <GraphStage
      what="Code"
      graph={data}
      look="dots"
      mode="graph"
      flow={null}
      colors={colors}
      face={face}
      levels={levels}
      legend={legend}
      leftOut={data.leftOut}
      sourceNote={`This repository from graphify${data.commit ? ` at ${data.commit.slice(0, 9)}` : ""} · view only`}
      cluster={cluster}
      choices={[]}
      onChoose={null}
      toolbar={null}
    />
  );
}

function Field({
  label,
  id,
  children,
}: {
  label: string;
  id: string;
  children: React.ReactNode;
}) {
  return (
    <div className="flex items-center gap-2">
      <span id={id} className="text-sm text-muted-foreground">
        {label}
      </span>
      {children}
    </div>
  );
}

interface StageProps {
  what: string;
  graph: BoardData | CodeData;
  look: "boxes" | "dots";
  mode: Mode;
  flow: FlowResult | null;
  colors: ProtoColors;
  face: (id: string) => NodeFace;
  levels: ReadonlyMap<string, number>;
  legend: { label: string; hue: Hue | null; count: number }[];
  leftOut: readonly LeftOut[];
  sourceNote: string;
  cluster?: (id: string) => number | undefined;
  choices: Choice[];
  onChoose: ((node: string, option: string) => void) | null;
  toolbar: React.ReactNode;
}

/** The canvas, its controls, the hover card and the pinned panel, shared by both tabs. */
function GraphStage(props: StageProps) {
  const { graph: data, look, mode, flow, colors, face, levels } = props;
  const graph = data.graph;
  const canvas = useRef<ProtoCanvasHandle>(null);
  const [depth, setDepth] = useState<Depth>("all");
  const [hover, setHover] = useState<string | null>(null);
  const [cursor, setCursor] = useState<string | null>(null);
  const [pinned, setPinned] = useState<string | null>(null);
  const [preview, setPreview] = useState<{
    node: string;
    option: string;
  } | null>(null);
  const [camera, setCamera] = useState(0);
  const [laying, setLaying] = useState(false);

  const focus = hover ?? cursor ?? pinned;
  const chain = useMemo(
    () => (focus === null ? null : walkChain(graph, focus, depth)),
    [graph, focus, depth],
  );
  const pinnedChain = useMemo(
    () => (pinned === null ? null : walkChain(graph, pinned, depth)),
    [graph, pinned, depth],
  );
  // In a graph of thousands a pinned chain is a speck at full view, so the
  // camera goes to it. The board fits on screen and keeps its camera.
  useEffect(() => {
    if (look !== "dots" || pinnedChain === null) return;
    canvas.current?.frame(chainIds(pinnedChain));
  }, [look, pinnedChain]);
  const previewTargets = useMemo(() => {
    if (preview === null || !("node" in data)) return null;
    const n = data.node.get(preview.node);
    const o = n?.options.find((x) => x.label === preview.option);
    return new Set(o?.changes ?? []);
  }, [preview, data]);

  const lit: Lit | null = useMemo(() => {
    if (previewTargets !== null)
      return { members: new Map(), preview: previewTargets };
    if (chain === null) return null;
    const members = new Map<string, "focus" | "up" | "down">();
    for (const id of chain.down.keys()) members.set(id, "down");
    for (const id of chain.up.keys()) members.set(id, "up");
    members.set(chain.focus, "focus");
    return { members, preview: null };
  }, [chain, previewTargets]);

  const byLevel = useMemo(() => {
    const m = new Map<number, string[]>();
    for (const [id, l] of levels) m.set(l, [...(m.get(l) ?? []), id]);
    return m;
  }, [levels]);

  const sortedAt = (level: number): string[] => {
    const ids = byLevel.get(level) ?? [];
    const where = canvas.current?.screenOfMany(ids) ?? new Map();
    const at = ids.map((id) => ({
      id,
      p: where.get(id) ?? { x: 0, y: 0 },
    }));
    at.sort((a, b) => a.p.y - b.p.y || a.p.x - b.p.x);
    return at.map((a) => a.id);
  };

  const moveTo = (id: string) => {
    setCursor(id);
    setHover(null);
    canvas.current?.reveal(id);
  };

  const onKey = (e: React.KeyboardEvent) => {
    const keys = [
      "ArrowLeft",
      "ArrowRight",
      "ArrowUp",
      "ArrowDown",
      "Enter",
      " ",
      "Escape",
    ];
    if (!keys.includes(e.key)) return;
    e.preventDefault();
    if (e.key === "Escape") {
      if (preview !== null) setPreview(null);
      else if (pinned !== null) setPinned(null);
      else setCursor(null);
      return;
    }
    const here = cursor ?? pinned;
    if (e.key === "Enter" || e.key === " ") {
      if (here !== null) setPinned(here);
      return;
    }
    const levelList = [...byLevel.keys()].sort((a, b) => a - b);
    if (here === null || !levels.has(here)) {
      const first = sortedAt(levelList[0] ?? 0)[0];
      if (first !== undefined) moveTo(first);
      return;
    }
    const level = levels.get(here) ?? 0;
    if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      const ids = sortedAt(level);
      const i = ids.indexOf(here) + (e.key === "ArrowDown" ? 1 : -1);
      if (i >= 0 && i < ids.length) moveTo(ids[i]);
      return;
    }
    const li = levelList.indexOf(level) + (e.key === "ArrowRight" ? 1 : -1);
    if (li < 0 || li >= levelList.length) return;
    const from = canvas.current?.screenOf(here);
    const ids = byLevel.get(levelList[li]) ?? [];
    const where = canvas.current?.screenOfMany(ids) ?? new Map();
    let best = ids[0];
    let gap = Number.POSITIVE_INFINITY;
    for (const id of ids) {
      const p = where.get(id);
      const d = p && from ? Math.abs(p.y - from.y) : 0;
      if (d < gap) {
        gap = d;
        best = id;
      }
    }
    if (best !== undefined) moveTo(best);
  };

  const card = hover ?? cursor;
  const cardAt =
    card === null ? null : (canvas.current?.screenOf(card) ?? null);
  // Re-read on camera moves: the card follows its node.
  void camera;
  const counts = chainCounts(pinnedChain ?? chain);
  const cursorFace = cursor === null ? null : face(cursor);
  const levelOfCursor = cursor === null ? null : levels.get(cursor);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-x-5 gap-y-2 border-b border-border px-4 py-2">
        {props.toolbar}
        <Field label="Steps" id="gp-steps">
          <ToggleGroup
            type="single"
            variant="outline"
            size="sm"
            value={String(depth)}
            onValueChange={(v) => {
              if (v === "1") setDepth(1);
              else if (v === "2") setDepth(2);
              else if (v === "all") setDepth("all");
            }}
            aria-labelledby="gp-steps"
          >
            <ToggleGroupItem value="1">1</ToggleGroupItem>
            <ToggleGroupItem value="2">2</ToggleGroupItem>
            <ToggleGroupItem value="all">All</ToggleGroupItem>
          </ToggleGroup>
          <span className="text-sm tabular-nums" aria-live="polite">
            {(pinnedChain ?? chain) ? (
              <>
                <b>{counts.up}</b> up · <b>{counts.down}</b> down
              </>
            ) : (
              <span className="text-muted-foreground">
                Point at a node to light its chain
              </span>
            )}
          </span>
        </Field>
        <span className="ml-auto text-xs text-muted-foreground">
          {props.sourceNote}
        </span>
      </div>
      <div className="relative flex min-h-0 flex-1">
        <div
          role="application"
          aria-roledescription="graph"
          // biome-ignore lint/a11y/noNoninteractiveTabindex: the graph is one keyboard stop; its arrow keys move between nodes
          tabIndex={0}
          aria-label={`${props.what} graph. Left and right move a level, up and down move a node, Enter pins, Escape unpins.`}
          onKeyDown={onKey}
          className="relative min-w-0 flex-1 outline-none focus-visible:ring-3 focus-visible:ring-ring/40 focus-visible:ring-inset"
        >
          <ProtoCanvas
            ref={canvas}
            graph={graph}
            look={look}
            mode={mode}
            flow={flow}
            colors={colors}
            face={face}
            lit={lit}
            cursor={cursor}
            pinned={pinned}
            cluster={props.cluster}
            onHover={setHover}
            onPick={(id) => {
              setPinned(id);
              setPreview(null);
              if (id !== null) setCursor(id);
            }}
            onCamera={() => setCamera((c) => c + 1)}
            onLayout={setLaying}
          />
          {laying ? (
            <div
              className="pointer-events-none absolute top-3 left-1/2 flex -translate-x-1/2 items-center gap-2 rounded-full border border-border bg-card px-3 py-1 text-sm shadow"
              role="status"
            >
              <Spinner className="size-4" /> Laying out{" "}
              {graph.order.toLocaleString()} nodes…
            </div>
          ) : null}
          {card !== null && cardAt !== null && card !== pinned ? (
            <HoverCard
              face={face(card)}
              at={cardAt}
              up={chain?.up.size ?? 0}
              down={chain?.down.size ?? 0}
              kind={describe(data, card)}
            />
          ) : null}
          <Legend
            rows={props.legend}
            colors={colors}
            leftOut={props.leftOut}
            drawn={{ nodes: graph.order, edges: graph.size }}
          />
          <p className="sr-only" aria-live="polite">
            {cursorFace === null
              ? ""
              : `${cursorFace.tag ? `${cursorFace.tag} ` : ""}${cursorFace.title}. Level ${levelOfCursor ?? "?"}. ${chain?.up.size ?? 0} up, ${chain?.down.size ?? 0} down.`}
          </p>
          <div className="pointer-events-none absolute right-3 bottom-3 flex items-center gap-1.5 rounded-lg border border-border bg-card/90 px-2.5 py-1.5 text-xs text-muted-foreground shadow-sm">
            <Kbd>←</Kbd>
            <Kbd>→</Kbd> level <Kbd>↑</Kbd>
            <Kbd>↓</Kbd> node <Kbd>Enter</Kbd> pin <Kbd>Esc</Kbd> unpin
          </div>
          <Button
            variant="outline"
            size="sm"
            className="absolute top-3 right-3"
            onClick={() => canvas.current?.fit()}
          >
            Fit
          </Button>
        </div>
        {pinned !== null && pinnedChain !== null ? (
          <SidePanel
            data={data}
            id={pinned}
            face={face(pinned)}
            kind={describe(data, pinned)}
            chain={pinnedChain}
            faceOf={face}
            preview={preview?.node === pinned ? preview.option : null}
            onPreview={(option) =>
              setPreview(option === null ? null : { node: pinned, option })
            }
            choices={props.choices.filter((c) => c.node === pinned)}
            onChoose={
              props.onChoose === null
                ? null
                : (o) => props.onChoose?.(pinned, o)
            }
            previewCount={previewTargets?.size ?? 0}
            onGo={(id) => {
              setPinned(id);
              setCursor(id);
              setPreview(null);
              canvas.current?.reveal(id);
            }}
            onClose={() => {
              setPinned(null);
              setPreview(null);
            }}
          />
        ) : null}
      </div>
    </div>
  );
}

function chainIds(chain: Chain): string[] {
  return [...chainMembers(chain)];
}

/** One line saying what a node is: its section on the board, its kind and place in code. */
export function describe(data: BoardData | CodeData, id: string): string {
  if ("node" in data) {
    const n = data.node.get(id);
    const section = n?.section ? data.sections.get(n.section) : null;
    return [n ? statusOf(n).label : null, section].filter(Boolean).join(" · ");
  }
  const kind = data.graph.getNodeAttribute(id, "kind");
  return [CODE_KIND_LABEL[kind] ?? kind, data.area.get(id)]
    .filter(Boolean)
    .join(" · ");
}

function HoverCard({
  face,
  at,
  up,
  down,
  kind,
}: {
  face: NodeFace;
  at: { x: number; y: number; r: number };
  up: number;
  down: number;
  kind: string;
}) {
  return (
    <div
      aria-hidden="true"
      className="pointer-events-none absolute z-10 w-64 rounded-xl border border-border bg-popover p-3 text-popover-foreground shadow-lg"
      // Above the node, where neither its left (relies on) nor right (relied on by) side is hidden.
      style={
        at.y - at.r > 150
          ? {
              left: at.x,
              top: at.y - at.r - 10,
              transform: "translate(-50%, -100%)",
            }
          : {
              left: at.x,
              top: at.y + at.r + 10,
              transform: "translate(-50%, 0)",
            }
      }
    >
      <div className="text-xs text-muted-foreground">{kind}</div>
      <div className="mt-0.5 font-semibold leading-snug">
        {face.tag ? `${face.tag} · ` : ""}
        {face.title}
      </div>
      <div className="mt-2 text-sm tabular-nums">
        <b>{up}</b> up · <b>{down}</b> down
      </div>
      <div className="mt-1 text-xs text-muted-foreground">Click to pin</div>
    </div>
  );
}

function Legend({
  rows,
  colors,
  leftOut,
  drawn,
}: {
  rows: { label: string; hue: Hue | null; count: number }[];
  colors: ProtoColors;
  leftOut: readonly LeftOut[];
  drawn: { nodes: number; edges: number };
}) {
  const [open, setOpen] = useState(false);
  const notDrawn = leftOut.reduce((a, l) => a + l.nodes, 0);
  const notDrawnEdges = leftOut.reduce((a, l) => a + l.edges, 0);
  return (
    <div className="absolute top-3 left-3 max-w-[calc(100%-6rem)] rounded-xl border border-border bg-card/95 px-3 py-2 text-sm shadow-sm">
      <ul className="flex flex-wrap items-center gap-x-4 gap-y-1">
        {rows.map((r) => (
          <li key={r.label} className="flex items-center gap-1.5">
            <span
              aria-hidden="true"
              className="size-3 shrink-0 rounded-full"
              style={{
                background:
                  r.hue === null
                    ? "var(--muted-foreground)"
                    : colors.hue[r.hue],
              }}
            />
            <span>{r.label}</span>
            <span className="tabular-nums text-muted-foreground">
              {r.count.toLocaleString()}
            </span>
          </li>
        ))}
        <li className="text-xs text-muted-foreground">
          {drawn.nodes.toLocaleString()} nodes · {drawn.edges.toLocaleString()}{" "}
          lines drawn
          {notDrawn + notDrawnEdges > 0 ? (
            <>
              {" · "}
              <button
                type="button"
                className={cn(
                  "underline underline-offset-2",
                  open && "font-medium text-foreground",
                )}
                aria-expanded={open}
                onClick={() => setOpen((o) => !o)}
              >
                not drawn
              </button>
            </>
          ) : null}
        </li>
      </ul>
      {open ? (
        <ul className="mt-1.5 space-y-1 text-xs">
          {leftOut.map((l) => (
            <li key={l.reason}>
              {[
                l.nodes ? `${l.nodes.toLocaleString()} nodes` : null,
                l.edges ? `${l.edges.toLocaleString()} lines` : null,
              ]
                .filter(Boolean)
                .join(", ")}
              : {l.reason}
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
