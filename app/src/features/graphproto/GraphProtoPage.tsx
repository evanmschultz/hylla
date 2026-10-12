/**
 * The graph prototype: the planning board as a lineage Flow (or a force
 * Graph), and this repository's code as a force Graph, on the app's own graph
 * code and themes.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/ui/kbd";
import { Spinner } from "@/components/ui/spinner";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { cn } from "@/lib/utils";
import { useTheme } from "@/modules/theme";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  type Chain,
  chainCounts,
  chainMembers,
  dependencyLevels,
  type Role,
  walkChain,
} from "./chain";
import { type Choice, useChoices } from "./choices";
import { type BoardNode, CODE_ORIGIN_LABEL } from "./compact";
import { type FlowResult, isolatedLabel, layoutFlow } from "./flowLayout";
import {
  BOX_H,
  BOX_W,
  type Lit,
  type Mode,
  type NodeFace,
  ProtoCanvas,
  type ProtoCanvasHandle,
} from "./ProtoCanvas";
import { circleRect, placeCard, type Rect } from "./placement";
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
import { type KeyNav, useStage } from "./useStage";

type Tab = "board" | "code";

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

/**
 * Loads once, the first time `on` is true, and keeps the result: the code
 * graph is 9 MB and 49k nodes, so leaving its tab must not cost a reload.
 */
function useLoaded<T>(
  load: (signal: AbortSignal) => Promise<T>,
  on: boolean,
): { data: T | null; error: string | null } {
  const [state, setState] = useState<{ data: T | null; error: string | null }>({
    data: null,
    error: null,
  });
  // Latches: once asked for, the load is wanted for the page's life.
  const [wanted, setWanted] = useState(on);
  if (on && !wanted) setWanted(true);
  useEffect(() => {
    if (!wanted) return;
    const ac = new AbortController();
    load(ac.signal).then(
      (data) => {
        if (!ac.signal.aborted) setState({ data, error: null });
      },
      (e: unknown) => {
        if (ac.signal.aborted) return;
        setState({
          data: null,
          error: e instanceof Error ? e.message : String(e),
        });
      },
    );
    return () => ac.abort();
  }, [load, wanted]);
  return state;
}

export function GraphProtoPage() {
  const [tab, setTab] = useState<Tab>("board");
  const board = useLoaded(loadBoard, true);
  const code = useLoaded(loadCode, tab === "code");
  const colors = useProtoColors();
  const { resolvedMode, setMode } = useTheme();
  // Held here, not in the Board tab, so a choice outlives a look at Code.
  const { choices, record } = useChoices();

  return (
    // Scrolls up and down only when the screen is too short for the graph's
    // least height under the controls (see GraphStage).
    <div className="flex h-dvh flex-col overflow-y-auto bg-background text-foreground">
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
          {(data) => (
            <BoardView
              data={data}
              colors={colors}
              choices={choices}
              onChoose={record}
            />
          )}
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

function BoardView({
  data,
  colors,
  choices,
  onChoose,
}: {
  data: BoardData;
  colors: ProtoColors;
  choices: readonly Choice[];
  onChoose: (node: string, option: string) => void;
}) {
  const [mode, setMode] = useState<Mode>("flow");
  const { flow, flowError } = useMemo((): {
    flow: FlowResult | null;
    flowError: string | null;
  } => {
    const nodes = data.graph
      .nodes()
      .map((id) => ({ id, width: BOX_W, height: BOX_H }));
    const edges: { from: string; to: string }[] = [];
    data.graph.forEachEdge((_e, _a, from, to) => edges.push({ from, to }));
    try {
      return { flow: layoutFlow({ nodes, edges }), flowError: null };
    } catch (e) {
      return {
        flow: null,
        flowError: e instanceof Error ? e.message : String(e),
      };
    }
  }, [data]);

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

  const legend = STATUS.map((s) => ({
    label: s.label,
    hue: s.hue as Hue | null,
    count: [...data.node.values()].filter((n) => statusOf(n).key === s.key)
      .length,
  }));

  // Graph draws the board as the Code graph draws code; each section is one
  // cluster, as each crate is there. The decisions linked to nothing are set
  // aside in their own block once the forces settle (see ProtoCanvas).
  const sectionIndex = useMemo(() => {
    const index = new Map<string, number>();
    for (const id of data.sections.keys()) index.set(id, index.size);
    return index;
  }, [data]);
  const cluster = useCallback(
    (id: string) => {
      const section = data.node.get(id)?.section;
      return section == null ? undefined : sectionIndex.get(section);
    },
    [data, sectionIndex],
  );

  return (
    <GraphStage
      what="Board"
      graph={data}
      look={mode === "graph" ? "dots" : "boxes"}
      mode={mode}
      flow={mode === "flow" ? flow : null}
      cluster={cluster}
      colors={colors}
      face={face}
      levels={levels}
      legend={legend}
      leftOut={data.leftOut}
      sourceNote={`Decisions from ${data.source.split("/").slice(-1)[0]} · lines are "shapes"`}
      choices={choices}
      onChoose={onChoose}
      isolatedLabel={isolatedLabel}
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
      toolbar={
        // Says plainly that no node here carries a summary.
        <Badge variant="outline" data-testid="gp-code-origin">
          {CODE_ORIGIN_LABEL[data.origin]}
        </Badge>
      }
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
  choices: readonly Choice[];
  onChoose: ((node: string, option: string) => void) | null;
  isolatedLabel?: (count: number) => string;
  toolbar: React.ReactNode;
}

/** The canvas, its controls, the hover card and the pinned panel, shared by both tabs. */
function GraphStage(props: StageProps) {
  const { graph: data, look, mode, flow, colors, face, levels } = props;
  const graph = data.graph;
  const canvas = useRef<ProtoCanvasHandle>(null);
  const region = useRef<HTMLDivElement>(null);
  const stage = useStage();
  const { depth, setDepth, hover, setHover, cursor, pinned, preview } = stage;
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
  // camera goes to it, with the picture around it still in view. Flow's
  // boxes fit on screen and keep their camera.
  useEffect(() => {
    if (look !== "dots" || pinnedChain === null) return;
    canvas.current?.frame(chainIds(pinnedChain), pinnedChain.focus);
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
    const members = new Map<string, Role>();
    for (const id of chain.down.keys()) members.set(id, "down");
    for (const id of chain.up.keys()) members.set(id, "up");
    members.set(chain.focus, "focus");
    return { members, preview: null };
  }, [chain, previewTargets]);

  const nav: KeyNav = {
    levels,
    where: (ids) => canvas.current?.screenOfMany(ids) ?? new Map(),
  };

  const onKey = (e: React.KeyboardEvent) => {
    const r = stage.key(e.key, nav);
    if (!r.handled) return;
    e.preventDefault();
    if (r.moved !== null) canvas.current?.reveal(r.moved);
  };

  /** Esc inside the side panel steps back as it does on the graph, and keeps focus in reach. */
  const onPanelEscape = () => {
    const closes = preview === null;
    stage.escape();
    if (closes) region.current?.focus();
  };

  const card = hover ?? cursor;
  const cardAt =
    card === null ? null : (canvas.current?.screenOf(card) ?? null);
  // Re-read on camera moves: the card follows its node.
  void camera;
  // The card hides no part of what is lit: the chain, or what an option touches.
  // The code graph's chains run to thousands; there the card only keeps off its own node.
  const cardAvoid: Rect[] =
    card === null || lit === null || look !== "boxes"
      ? []
      : (canvas.current?.footprints(lit.preview ?? [...lit.members.keys()]) ??
        []);
  const view = canvas.current?.size() ?? { w: 0, h: 0 };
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
        {/* Off the canvas, so it never sits on a node or a name. */}
        <Button
          variant="outline"
          size="sm"
          onClick={() => canvas.current?.fit()}
        >
          Fit
        </Button>
      </div>
      {/* Side by side when there is room; below the graph on a narrow screen,
          so the graph keeps its width and nothing scrolls sideways. Stacked,
          never shorter than room for a graph worth looking at and a pinned
          panel with its heading and a few lines: on a short phone the page
          scrolls down to it instead. Docked right, the panel scrolls on its
          own and needs no such floor. */}
      <div className="relative flex min-h-[24rem] flex-1 flex-col md:min-h-0 md:flex-row">
        <div
          ref={region}
          role="application"
          aria-roledescription="graph"
          // biome-ignore lint/a11y/noNoninteractiveTabindex: the graph is one keyboard stop; its arrow keys move between nodes
          tabIndex={0}
          aria-label={`${props.what} graph. Left and right move a level, up and down move a node, Enter pins, Escape unpins.`}
          onKeyDown={onKey}
          className="relative min-h-0 min-w-0 flex-1 outline-none focus-visible:ring-3 focus-visible:ring-ring/40 focus-visible:ring-inset"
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
            onPick={stage.pick}
            onCamera={() => setCamera((c) => c + 1)}
            onLayout={setLaying}
            isolatedLabel={props.isolatedLabel}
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
              view={view}
              avoid={cardAvoid}
              up={chain?.up.size ?? 0}
              down={chain?.down.size ?? 0}
              kind={describe(data, card)}
            />
          ) : null}
          <p className="sr-only" aria-live="polite">
            {cursorFace === null
              ? ""
              : `${cursorFace.tag ? `${cursorFace.tag} ` : ""}${cursorFace.title}. Level ${levelOfCursor ?? "?"}. ${chain?.up.size ?? 0} up, ${chain?.down.size ?? 0} down.`}
          </p>
        </div>
        {pinned !== null && pinnedChain !== null ? (
          <SidePanel
            // A new pin is a new panel: "Show all" on one node is not a
            // choice about the next.
            key={pinned}
            data={data}
            id={pinned}
            face={face(pinned)}
            kind={describe(data, pinned)}
            chain={pinnedChain}
            faceOf={face}
            preview={preview?.node === pinned ? preview.option : null}
            onPreview={(option) =>
              stage.setPreview(
                option === null ? null : { node: pinned, option },
              )
            }
            choices={props.choices.filter((c) => c.node === pinned)}
            onChoose={
              props.onChoose === null
                ? null
                : (o) => props.onChoose?.(pinned, o)
            }
            previewCount={previewTargets?.size ?? 0}
            onGo={(id) => {
              stage.pick(id);
              canvas.current?.reveal(id);
            }}
            onEscape={onPanelEscape}
            onClose={() => {
              stage.unpin();
              region.current?.focus();
            }}
          />
        ) : null}
      </div>
      {/* The legend and the keys get a strip of their own, so they never sit
          on a node, a name or a control. */}
      <div className="flex flex-wrap items-center gap-x-6 gap-y-1.5 border-t border-border bg-background px-4 py-1.5">
        <Legend
          rows={props.legend}
          colors={colors}
          leftOut={props.leftOut}
          drawn={{ nodes: graph.order, edges: graph.size }}
        />
        <div
          data-testid="gp-keys"
          className="ml-auto flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground"
        >
          {/* Each key stays on one line with what it does when the strip wraps. */}
          <span className="inline-flex items-center gap-1.5 whitespace-nowrap">
            <Kbd>←</Kbd> <Kbd>→</Kbd> level
          </span>
          <span className="inline-flex items-center gap-1.5 whitespace-nowrap">
            <Kbd>↑</Kbd> <Kbd>↓</Kbd> node
          </span>
          <span className="inline-flex items-center gap-1.5 whitespace-nowrap">
            <Kbd>Enter</Kbd> pin
          </span>
          <span className="inline-flex items-center gap-1.5 whitespace-nowrap">
            <Kbd>Esc</Kbd> unpin
          </span>
        </div>
      </div>
    </div>
  );
}

function chainIds(chain: Chain): string[] {
  return [...chainMembers(chain)];
}

/** One line saying what a node is: its section on the board, its kind and place in code. */
function describe(data: BoardData | CodeData, id: string): string {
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
  view,
  avoid,
  up,
  down,
  kind,
}: {
  face: NodeFace;
  at: { x: number; y: number; r: number };
  view: { w: number; h: number };
  avoid: readonly Rect[];
  up: number;
  down: number;
  kind: string;
}) {
  const self = useRef<HTMLDivElement>(null);
  // Placed from its real size: a long title makes it taller.
  const [size, setSize] = useState({ w: 256, h: 120 });
  useLayoutEffect(() => {
    const el = self.current;
    if (el === null) return;
    const w = el.offsetWidth;
    const h = el.offsetHeight;
    if (w !== size.w || h !== size.h) setSize({ w, h });
  });
  // Above the node first, where neither its left (relies on) nor right
  // (relied on by) side is hidden; elsewhere when that would hide the chain.
  const spot = placeCard(at, size, view, [
    circleRect(at.x, at.y, at.r),
    ...avoid,
  ]);
  return (
    <div
      ref={self}
      aria-hidden="true"
      data-testid="gp-hover-card"
      className="pointer-events-none absolute z-10 w-64 rounded-xl border border-border bg-popover p-3 text-popover-foreground shadow-lg"
      style={{ left: spot.left, top: spot.top }}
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
    <div className="min-w-0 text-sm">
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
