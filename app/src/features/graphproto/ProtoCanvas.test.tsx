// @vitest-environment jsdom

import { toGraphology } from "@/features/graph/toGraphology";
import { act, cleanup, render, waitFor } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FlowResult } from "./flowLayout";
import {
  type NodeFace,
  ProtoCanvas,
  type ProtoCanvasHandle,
} from "./ProtoCanvas";
import type { Hue, ProtoColors, Rgba } from "./themeColors";

/** What the stand-in renderer was asked, and the camera it reports. */
const cam = vi.hoisted(() => ({
  /** Screen px per space unit, as the camera's zoom sets it. */
  k: 1,
  zoom: 1,
  /** Every point's size, as `getPointRadiusByIndex` reports it. */
  size: 0,
  wheels: 0,
  starts: 0,
  /** Times the renderer's input was built from a graph. */
  inputs: 0,
  fits: [] as number[][],
  config: null as null | Record<string, unknown>,
  partials: [] as Record<string, unknown>[],
  /** The resize callbacks the canvas registered, to fire as a resize would. */
  resized: [] as (() => void)[],
  last: null as null | {
    setPointPositions(p: ArrayLike<number>): void;
    getPointPositions(): number[];
  },
}));

// cosmos.gl draws with WebGL, which jsdom has none of. This stands in for it at
// its own API: it keeps the positions it is given and maps space to screen at
// `cam.k`. Its radius clamps as cosmos.gl's own does: never under one screen
// pixel across, whatever the zoom. The real renderer is checked by driving the
// real app.
vi.mock("@cosmos.gl/graph", () => {
  class Graph {
    isReady = true;
    ready = Promise.resolve();
    private pos: number[] = [];
    constructor(host: HTMLElement, config: Record<string, unknown>) {
      cam.config = config;
      cam.last = this;
      // The canvas the zoom listens on, as cosmos.gl's d3 zoom does.
      const canvas = document.createElement("canvas");
      canvas.addEventListener("wheel", () => {
        cam.wheels += 1;
      });
      canvas.addEventListener("dblclick", () => {
        cam.wheels += 1;
      });
      host.appendChild(canvas);
    }
    setPointPositions(p: ArrayLike<number>) {
      this.pos = Array.from(p);
    }
    getPointPositions() {
      return this.pos;
    }
    spaceToScreenPosition([x, y]: [number, number]): [number, number] {
      return [x * cam.k, y * cam.k];
    }
    spaceToScreenRadius(r: number) {
      const across = 2 * r * cam.k;
      return across <= 0 ? 0 : Math.max(across, 1) / 2;
    }
    getPointRadiusByIndex() {
      return cam.size;
    }
    getZoomLevel() {
      return cam.zoom;
    }
    setLinks() {}
    setPointClusters() {}
    setPointColors() {}
    setPointSizes() {}
    setLinkColors() {}
    setLinkStrength() {}
    setLinkWidths() {}
    setConfigPartial(c: Record<string, unknown>) {
      cam.partials.push(c);
    }
    render() {}
    stop() {}
    unpause() {}
    start() {
      cam.starts += 1;
    }
    fitView() {}
    fitViewByPointPositions(p: ArrayLike<number>) {
      cam.fits.push(Array.from(p));
    }
    fitViewByPointIndices(at: number[]) {
      cam.fits.push(at.flatMap((i) => [this.pos[i * 2], this.pos[i * 2 + 1]]));
    }
    zoomToPointByIndex() {}
    destroy() {}
  }
  return { Graph };
});

// Counts the builds of the renderer's input; the real build runs.
vi.mock("@/features/graph/toCosmos", async (orig) => {
  const real = await orig<typeof import("@/features/graph/toCosmos")>();
  return {
    ...real,
    toCosmos: (...a: Parameters<typeof real.toCosmos>) => {
      cam.inputs += 1;
      return real.toCosmos(...a);
    },
  };
});

beforeEach(() => {
  cam.k = 1;
  cam.zoom = 1;
  cam.size = 0;
  cam.wheels = 0;
  cam.starts = 0;
  cam.inputs = 0;
  cam.fits = [];
  cam.config = null;
  cam.partials = [];
  cam.resized = [];
  cam.last = null;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(cb: () => void) {
        cam.resized.push(cb);
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  // jsdom measures no text; placement then uses its own estimate.
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const graph = toGraphology({
  nodes: ["a", "b", "c"].map((id) => ({
    id,
    name: id,
    kind: "k",
    has_children: false,
    enriched: false,
  })),
  edges: [],
  node_total: 3,
  edge_total: 0,
  truncated: false,
  excluded: {
    nodes: 0,
    nodes_by_kind: {},
    edges_dangling_filtered: 0,
    edges_dangling_unresolved: 0,
  },
  concept_groups: [],
});

const grey: Rgba = [0.5, 0.5, 0.5, 1];
const hues: Hue[] = ["blue", "magenta", "yellow", "green", "cyan", "red"];
const colors: ProtoColors = {
  mode: "light",
  background: [1, 1, 1, 1],
  foreground: [0, 0, 0, 1],
  muted: grey,
  primary: [0.2, 0.4, 0.7, 1],
  hue: Object.fromEntries(hues.map((h) => [h, "#888888"])) as Record<
    Hue,
    string
  >,
  hueRgba: Object.fromEntries(hues.map((h) => [h, grey])) as Record<Hue, Rgba>,
  other: grey,
};

const face = (id: string): NodeFace => ({
  title: `Node ${id}`,
  tag: id.toUpperCase(),
  hue: null,
  flag: null,
});

/** Flow boxes are 236 wide: 100 apart they meet, 200 apart in y they do not. */
function flow(b: { x: number; y: number }): FlowResult {
  return {
    positions: new Map([
      ["a", { x: 0, y: 0 }],
      ["b", b],
      ["c", { x: 0, y: 400 }],
    ]),
    column: new Map(),
    blocks: [],
  };
}

const MEETING = flow({ x: 100, y: 0 });
const APART = flow({ x: 0, y: 200 });

function canvas(
  mode: "graph" | "flow",
  f: FlowResult,
  pinned: string | null = null,
) {
  return (
    <ProtoCanvas
      graph={graph}
      look="boxes"
      mode={mode}
      flow={f}
      colors={colors}
      face={face}
      lit={null}
      cursor="a"
      pinned={pinned}
      onHover={() => {}}
      onPick={() => {}}
      onCamera={() => {}}
    />
  );
}

const covering = (root: HTMLElement) => root.dataset.namesCovering;

describe("ProtoCanvas: data-names-covering, which the real-app check reads", () => {
  it("is Flow's own count after Graph, never the count Graph left", async () => {
    const { container, rerender } = render(canvas("graph", APART));
    const root = container.firstElementChild as HTMLElement;
    // jsdom lays nothing out, so the canvas is 0 by 0 and the asked-for name
    // has no side inside it: Graph counts it.
    await waitFor(() => expect(covering(root)).toBe("1"));
    rerender(canvas("flow", APART));
    await waitFor(() => expect(covering(root)).toBe("0"));
  });

  it("counts again in Flow on every paint: a box the reader asked for meeting another, then not", async () => {
    const { container, rerender } = render(canvas("flow", MEETING));
    const root = container.firstElementChild as HTMLElement;
    await waitFor(() => expect(covering(root)).toBe("1"));
    rerender(canvas("flow", APART));
    await waitFor(() => expect(covering(root)).toBe("0"));
    rerender(canvas("flow", MEETING));
    await waitFor(() => expect(covering(root)).toBe("1"));
  });
});

describe("ProtoCanvas: Flow boxes at a narrow width", () => {
  // At 390 px the fitted camera is far out, and cosmos.gl's radius stops
  // shrinking at one pixel: boxes sized from it came out four times too big
  // and lay on top of each other.
  it("scales each box with the spacing between boxes, however far out the camera is", async () => {
    cam.k = 0.1;
    const { container } = render(canvas("flow", APART));
    const box = () =>
      container.querySelector<HTMLElement>('[data-node-id="b"]')?.style
        .transform ?? "";
    await waitFor(() => expect(box()).toContain("scale("));
    expect(box()).toContain("scale(0.1)");
  });
});

describe("ProtoCanvas: zoom", () => {
  // Sixty wheel-ins took cosmos.gl to a zoom of 2e21; Fit from there wrote
  // thousands of NaN path errors.
  it("stops zooming in at a ceiling, and still zooms out from it", async () => {
    const { container } = render(canvas("flow", APART));
    const el = await waitFor(() => {
      const c = container.querySelector("canvas");
      if (c === null) throw new Error("no canvas yet");
      return c;
    });
    const wheel = (deltaY: number) =>
      el.dispatchEvent(new WheelEvent("wheel", { deltaY, bubbles: true }));
    cam.zoom = 1;
    wheel(-100);
    expect(cam.wheels).toBe(1);
    cam.zoom = 1e9;
    wheel(-100);
    el.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    expect(cam.wheels).toBe(1);
    wheel(100);
    expect(cam.wheels).toBe(2);
  });
});

/** A graph of `n` points with long names, for the dots look. */
function namedGraph(n: number) {
  const ids = Array.from({ length: n }, (_, i) => `n${i}`);
  return toGraphology({
    nodes: ids.map((id) => ({
      id,
      name: `${id} a name long enough to run off`,
      kind: "k",
      has_children: false,
      enriched: false,
    })),
    edges: [],
    node_total: n,
    edge_total: 0,
    truncated: false,
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 0,
      edges_dangling_unresolved: 0,
    },
    concept_groups: [],
  });
}

const hued = (id: string): NodeFace => ({
  title: id,
  tag: null,
  hue: "blue",
  flag: null,
});

function dots(
  g: ReturnType<typeof namedGraph>,
  ref?: React.Ref<ProtoCanvasHandle>,
  more: {
    pinned?: string | null;
    cluster?: (id: string) => number | undefined;
  } = {},
) {
  return (
    <ProtoCanvas
      ref={ref}
      graph={g}
      look="dots"
      mode="graph"
      flow={null}
      colors={colors}
      face={hued}
      lit={null}
      cursor={null}
      pinned={more.pinned ?? null}
      cluster={more.cluster}
      onHover={() => {}}
      onPick={() => {}}
      onCamera={() => {}}
    />
  );
}

/** jsdom lays nothing out; give every element a 400 by 300 box. */
function sized() {
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(400);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(300);
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
    x: 0,
    y: 0,
    left: 0,
    top: 0,
    right: 400,
    bottom: 300,
    width: 400,
    height: 300,
    toJSON: () => ({}),
  });
}

describe("ProtoCanvas: names in the dots look", () => {
  // At 390 px names were cut off at the canvas's left edge.
  it("keeps a name whole inside the canvas when its point sits at the edge", async () => {
    sized();
    const { container } = render(dots(namedGraph(2)));
    // Placed once the renderer is ready and the forces start.
    await waitFor(() => expect(cam.starts).toBe(1));
    await act(async () => {
      cam.last?.setPointPositions([0, 150, 400, 150]);
      (cam.config?.onZoom as (e: unknown, user: boolean) => void)({}, false);
    });
    const xs = async () =>
      waitFor(() => {
        const found = [...container.querySelectorAll<HTMLElement>(".gp-label")];
        if (found.length < 2) throw new Error("names not written yet");
        return found.map((l) =>
          Number.parseFloat(
            /translate3d\(([-\d.]+)px/.exec(l.style.transform)?.[1] ?? "NaN",
          ),
        );
      });
    const [left, right] = (await xs()).sort((a, b) => a - b);
    expect(left).toBeGreaterThan(50);
    expect(right).toBeLessThan(350);
  });

  /** Moves the points and repaints, as a camera move does. */
  const placeAt = async (pos: number[]) => {
    await waitFor(() => expect(cam.starts).toBe(1));
    await act(async () => {
      cam.last?.setPointPositions(pos);
      (cam.config?.onZoom as (e: unknown, user: boolean) => void)({}, false);
    });
  };
  /** Each written name: its index in the graph and the box it takes, as drawn. */
  const written = (container: HTMLElement) =>
    waitFor(() => {
      const found = [...container.querySelectorAll<HTMLElement>(".gp-label")];
      if (found.length === 0) throw new Error("no names written yet");
      return found.map((l) => {
        const [, x, y] = /translate3d\(([-\d.]+)px, ([-\d.]+)px/.exec(
          l.style.transform,
        ) ?? ["", "NaN", "NaN"];
        // `.gp-label`: 6.4 px a character at its type size, 6 px padding a side.
        const half = ((l.textContent ?? "").length * 6.4) / 2 + 6;
        return {
          text: l.textContent ?? "",
          left: Number(x) - half,
          right: Number(x) + half,
          top: Number(y),
        };
      });
    });

  // At 390 px a name kept inside the canvas slid onto its neighbour's name.
  it("never writes one name over another, once each is kept inside the canvas", async () => {
    sized();
    const { container } = render(dots(namedGraph(2)));
    // Apart as points; the left name slides right to stay whole.
    await placeAt([0, 150, 220, 150]);
    const names = await written(container);
    for (const a of names)
      for (const b of names)
        if (a !== b && Math.abs(a.top - b.top) < 18)
          expect(a.right <= b.left || b.right <= a.left).toBe(true);
  });

  // On the board at 390 px names lay across the dots next to them.
  it("on a board, writes no name across another dot", async () => {
    sized();
    cam.size = 10;
    const { container } = render(dots(namedGraph(2)));
    // n1's dot sits just under n0, where n0's name would go.
    await placeAt([200, 100, 200, 125]);
    const names = await written(container);
    // Each name's box (17.5 px tall at 16 px type) and the other dot (radius 5).
    const dotsAt = [
      { x: 200, y: 100 },
      { x: 200, y: 125 },
    ];
    for (const n of names) {
      const other = dotsAt[n.text.startsWith("n0 ") ? 1 : 0];
      const dx = other.x - Math.min(Math.max(other.x, n.left), n.right);
      const dy = other.y - Math.min(Math.max(other.y, n.top), n.top + 17.5);
      expect(dx * dx + dy * dy).toBeGreaterThanOrEqual(25);
    }
  });
});

describe("ProtoCanvas: decisions linked to nothing, in a board Graph", () => {
  // Pushed out by the forces, a few unlinked decisions sat far off, and the
  // fit spent half the canvas on the space between them and the rest.
  it("sets them in a named block under the rest, inside its width", async () => {
    sized();
    const ids = ["a", "b", "c", "d", "x", "y", "z"];
    const g = toGraphology({
      nodes: ids.map((id) => ({
        id,
        name: id,
        kind: "k",
        has_children: false,
        enriched: false,
      })),
      edges: [
        ["a", "b"],
        ["b", "c"],
        ["c", "d"],
      ].map(([from, to]) => ({
        from,
        to,
        edge_family: "depends_on",
        relation_kind: "shaped by",
      })),
      node_total: ids.length,
      edge_total: 3,
      truncated: false,
      excluded: {
        nodes: 0,
        nodes_by_kind: {},
        edges_dangling_filtered: 0,
        edges_dangling_unresolved: 0,
      },
      concept_groups: [],
    });
    const { container } = render(
      <ProtoCanvas
        graph={g}
        look="dots"
        mode="graph"
        flow={null}
        colors={colors}
        face={hued}
        lit={null}
        cursor={null}
        pinned={null}
        onHover={() => {}}
        onPick={() => {}}
        onCamera={() => {}}
        isolatedLabel={(n) => `Linked to nothing (${n})`}
      />,
    );
    await waitFor(() => expect(cam.starts).toBe(1));
    // The chain a-b-c-d across the middle; x, y, z thrown far to the left.
    await act(async () => {
      cam.last?.setPointPositions([
        100, 100, 160, 120, 220, 100, 280, 120, -900, 0, -950, 40, -900, 80,
      ]);
      (cam.config?.onSimulationEnd as () => void)();
    });
    const p = cam.last?.getPointPositions() ?? [];
    const linked = [0, 1, 2, 3];
    const left = Math.min(...linked.map((i) => p[i * 2]));
    const right = Math.max(...linked.map((i) => p[i * 2]));
    const bottom = Math.max(...linked.map((i) => p[i * 2 + 1]));
    for (const i of [4, 5, 6]) {
      expect(p[i * 2]).toBeGreaterThanOrEqual(left);
      expect(p[i * 2]).toBeLessThanOrEqual(right);
      // The stand-in's screen y grows with its space y: under is bigger.
      expect(p[i * 2 + 1]).toBeGreaterThan(bottom);
    }
    await waitFor(() =>
      expect(container.textContent).toContain("Linked to nothing (3)"),
    );
  });
});

describe("ProtoCanvas: a settled Graph fills the canvas's shape", () => {
  // The board's force layout came out round on a wide canvas, so the fit left
  // half the width empty; on a phone it came out wide on a tall canvas.
  it("spreads its groups along the canvas's long side, keeping each group's own shape", async () => {
    sized();
    const g = namedGraph(6);
    render(
      dots(g, undefined, {
        cluster: (id) => Number(id.slice(1)) % 3,
      }),
    );
    await waitFor(() => expect(cam.starts).toBe(1));
    // Three groups of two, stacked: 100 wide and 150 tall on a 400 by 300 canvas.
    const tall = [50, 100, 130, 175, 90, 250, 70, 100, 150, 175, 110, 250];
    await act(async () => {
      cam.last?.setPointPositions(tall);
      (cam.config?.onSimulationEnd as () => void)();
    });
    const p = cam.last?.getPointPositions() ?? [];
    const xs = p.filter((_, i) => i % 2 === 0);
    const ys = p.filter((_, i) => i % 2 === 1);
    const aspect =
      (Math.max(...xs) - Math.min(...xs)) / (Math.max(...ys) - Math.min(...ys));
    expect(aspect).toBeGreaterThan((400 / 300) * 0.95);
    expect(aspect).toBeLessThan((400 / 300) * 1.05);
    // Inside a group nothing moved apart: n0 and n3 are still 20 apart, side by side.
    for (const [a, b] of [
      [0, 3],
      [1, 4],
      [2, 5],
    ]) {
      expect(p[b * 2] - p[a * 2]).toBeCloseTo(20);
      expect(p[b * 2 + 1] - p[a * 2 + 1]).toBeCloseTo(0);
    }
  });
});

describe("ProtoCanvas: framing a pinned chain", () => {
  const bounds = (p: number[]) => {
    const xs = p.filter((_, i) => i % 2 === 0);
    const ys = p.filter((_, i) => i % 2 === 1);
    return {
      left: Math.min(...xs),
      right: Math.max(...xs),
      top: Math.min(...ys),
      bottom: Math.max(...ys),
    };
  };
  const placed = async (ref: React.RefObject<ProtoCanvasHandle | null>) => {
    await waitFor(() => expect(ref.current).not.toBeNull());
    await waitFor(() =>
      expect(cam.last?.getPointPositions().length).toBeGreaterThan(0),
    );
    return bounds(cam.last?.getPointPositions() ?? []);
  };

  // Framing one node of the board zoomed onto that node alone, so the rest
  // vanished instead of reading as context.
  it("keeps a small graph whole in view around one pinned node", async () => {
    const ref = createRef<ProtoCanvasHandle>();
    render(dots(namedGraph(40), ref));
    const all = await placed(ref);
    cam.fits = [];
    act(() => ref.current?.frame(["n7"]));
    expect(cam.fits).toHaveLength(1);
    const framed = bounds(cam.fits[0]);
    expect(framed.left).toBeLessThanOrEqual(all.left);
    expect(framed.right).toBeGreaterThanOrEqual(all.right);
    expect(framed.top).toBeLessThanOrEqual(all.top);
    expect(framed.bottom).toBeGreaterThanOrEqual(all.bottom);
  });

  it("still moves in on one node of a big graph, keeping a ring of context", async () => {
    const ref = createRef<ProtoCanvasHandle>();
    render(dots(namedGraph(2000), ref));
    const all = await placed(ref);
    cam.fits = [];
    act(() => ref.current?.frame(["n7"]));
    const framed = bounds(cam.fits[0]);
    const width = all.right - all.left;
    expect(framed.right - framed.left).toBeLessThan(width / 2);
    expect(framed.right - framed.left).toBeGreaterThan(width / 20);
  });

  // In Code, `release.yml` sits in an empty stretch: a frame sized as a share
  // of the whole picture showed it and its two parents, and nothing else.
  // On a phone the pinned panel opens under the graph just after the camera
  // framed the chain, so the canvas shrank and a parent fell off its edge.
  it("frames the chain again when the canvas changes size", async () => {
    const ref = createRef<ProtoCanvasHandle>();
    render(dots(namedGraph(2000), ref));
    await placed(ref);
    act(() => (cam.config?.onSimulationEnd as () => void)());
    act(() => ref.current?.frame(["n7"]));
    const first = cam.fits[cam.fits.length - 1];
    cam.fits = [];
    act(() => {
      for (const cb of cam.resized) cb();
    });
    await waitFor(() => expect(cam.fits).toHaveLength(1));
    expect(cam.fits[0]).toEqual(first);
  });

  it("frames a pin in an empty region with the nodes nearest it", async () => {
    const ref = createRef<ProtoCanvasHandle>();
    render(dots(namedGraph(2000), ref));
    await placed(ref);
    // The rest on a 45-wide grid 22 apart; n7 far off on its own.
    const pos = Array.from({ length: 2000 }, (_, i) =>
      i === 7 ? [5000, 5000] : [(i % 45) * 22, Math.floor(i / 45) * 22],
    ).flat();
    act(() => cam.last?.setPointPositions(pos));
    cam.fits = [];
    act(() => ref.current?.frame(["n7"]));
    const b = bounds(cam.fits[0]);
    let around = 0;
    for (let i = 0; i < 2000; i += 1) {
      const [x, y] = [pos[i * 2], pos[i * 2 + 1]];
      if (i !== 7 && x >= b.left && x <= b.right && y >= b.top && y <= b.bottom)
        around += 1;
    }
    expect(around).toBeGreaterThanOrEqual(150);
  });

  // Greyed to a tenth, the nodes around a pinned code chain did not show at all.
  it("greys the rest of a big graph only so far that it still reads while a node is pinned", async () => {
    const g = namedGraph(2000);
    const { rerender } = render(dots(g));
    await waitFor(() => expect(cam.starts).toBe(1));
    rerender(dots(g, undefined, { pinned: "n7" }));
    const greyout = () => {
      const set = cam.partials.filter((c) => "pointGreyoutOpacity" in c);
      return set.length === 0
        ? (cam.config?.pointGreyoutOpacity as number)
        : (set[set.length - 1].pointGreyoutOpacity as number);
    };
    await waitFor(() => expect(greyout()).toBeGreaterThanOrEqual(0.3));
    // Unpinned, a chain lit at full view still stands out from 2000 others.
    rerender(dots(g));
    await waitFor(() => expect(greyout()).toBeLessThanOrEqual(0.1));
  });
});

describe("ProtoCanvas: Flow on a narrow canvas", () => {
  /** A lineage 3000 layout units wide: whole on 400 px, a title is 2 px tall. */
  const WIDE: FlowResult = {
    positions: new Map([
      ["a", { x: 0, y: 0 }],
      ["b", { x: 1500, y: 0 }],
      ["c", { x: 3000, y: 400 }],
    ]),
    column: new Map(),
    blocks: [],
  };
  const lastFit = () => {
    const p: number[] = cam.fits[cam.fits.length - 1] ?? [];
    const xs = p.filter((_, i) => i % 2 === 0);
    const ys = p.filter((_, i) => i % 2 === 1);
    return {
      left: Math.min(...xs),
      right: Math.max(...xs),
      top: Math.min(...ys),
      bottom: Math.max(...ys),
    };
  };
  const spot = (i: number) => {
    const p = cam.last?.getPointPositions() ?? [];
    return { x: p[i * 2], y: p[i * 2 + 1] };
  };
  const holds = (b: ReturnType<typeof lastFit>, s: { x: number; y: number }) =>
    s.x >= b.left && s.x <= b.right && s.y >= b.top && s.y <= b.bottom;

  // At 390 px the whole board fitted at a fifth of full size: no title read.
  it("starts at a size its titles read at, on the start of the lineage", async () => {
    sized();
    render(canvas("flow", WIDE));
    await waitFor(() => expect(cam.fits.length).toBeGreaterThan(0));
    const b = lastFit();
    // 400 px across at 0.7 of full size or more shows at most 571 layout units.
    expect(b.right - b.left).toBeLessThanOrEqual(400 / 0.7);
    expect(holds(b, spot(0))).toBe(true);
  });

  it("starts on the pinned box when one is pinned", async () => {
    sized();
    render(canvas("flow", WIDE, "c"));
    await waitFor(() => expect(cam.fits.length).toBeGreaterThan(0));
    const b = lastFit();
    expect(b.right - b.left).toBeLessThanOrEqual(400 / 0.7);
    expect(holds(b, spot(2))).toBe(true);
  });

  // Pinned by the keys at 390 px, the box sat half off the canvas's edge.
  it("brings a box pinned later into view at that size", async () => {
    sized();
    const { rerender } = render(canvas("flow", WIDE));
    await waitFor(() => expect(cam.fits.length).toBeGreaterThan(0));
    rerender(canvas("flow", WIDE, "c"));
    await waitFor(() => expect(holds(lastFit(), spot(2))).toBe(true));
    expect(lastFit().right - lastFit().left).toBeLessThanOrEqual(400 / 0.7);
  });

  it("still fits a Flow whole when its titles read whole", async () => {
    sized();
    render(canvas("flow", APART));
    await waitFor(() => expect(cam.fits.length).toBeGreaterThan(0));
    const b = lastFit();
    for (const i of [0, 1, 2]) expect(holds(b, spot(i))).toBe(true);
  });
});

describe("ProtoCanvas: coming back to a graph", () => {
  // Every return to the Code tab ran the 49k-node force layout again.
  it("keeps the settled layout, and runs the forces only the first time", async () => {
    const g = namedGraph(3);
    const first = render(dots(g));
    await waitFor(() => expect(cam.starts).toBe(1));
    await act(async () => {
      cam.last?.setPointPositions([1, 2, 3, 4, 5, 6]);
      (cam.config?.onSimulationEnd as () => void)();
    });
    first.unmount();

    render(dots(g));
    await waitFor(() =>
      expect(cam.last?.getPointPositions()).toEqual([1, 2, 3, 4, 5, 6]),
    );
    expect(cam.starts).toBe(1);
  });

  // Each return to Code rebuilt the renderer's input for all 49k nodes.
  it("builds the renderer's input once per graph, however often it is shown", async () => {
    const g = namedGraph(3);
    render(dots(g)).unmount();
    render(dots(g)).unmount();
    render(dots(g));
    await waitFor(() => expect(cam.last).not.toBeNull());
    expect(cam.inputs).toBe(1);
  });
});
