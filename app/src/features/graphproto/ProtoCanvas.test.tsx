// @vitest-environment jsdom

import { toGraphology } from "@/features/graph/toGraphology";
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FlowResult } from "./flowLayout";
import { type NodeFace, ProtoCanvas } from "./ProtoCanvas";
import type { Hue, ProtoColors, Rgba } from "./themeColors";

// cosmos.gl draws with WebGL, which jsdom has none of. This stands in for it at
// its own API: it keeps the positions it is given and maps space to screen
// one to one. The real renderer is checked by driving the real app.
vi.mock("@cosmos.gl/graph", () => {
  class Graph {
    isReady = true;
    ready = Promise.resolve();
    private pos: number[] = [];
    setPointPositions(p: ArrayLike<number>) {
      this.pos = Array.from(p);
    }
    getPointPositions() {
      return this.pos;
    }
    spaceToScreenPosition([x, y]: [number, number]): [number, number] {
      return [x, y];
    }
    spaceToScreenRadius(r: number) {
      return r;
    }
    getPointRadiusByIndex() {
      return 0;
    }
    getZoomLevel() {
      return 1;
    }
    setLinks() {}
    setPointClusters() {}
    setPointColors() {}
    setPointSizes() {}
    setLinkColors() {}
    setLinkStrength() {}
    setLinkWidths() {}
    setConfigPartial() {}
    render() {}
    stop() {}
    unpause() {}
    start() {}
    fitView() {}
    fitViewByPointPositions() {}
    fitViewByPointIndices() {}
    zoomToPointByIndex() {}
    destroy() {}
  }
  return { Graph };
});

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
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

function canvas(mode: "graph" | "flow", f: FlowResult) {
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
      pinned={null}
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
