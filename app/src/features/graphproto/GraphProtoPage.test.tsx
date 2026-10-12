// @vitest-environment jsdom

import { toGraphology } from "@/features/graph/toGraphology";
import type { GraphView } from "@/lib/hylla/types";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { forwardRef, useImperativeHandle } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BoardNode } from "./compact";
import type { BoardData } from "./protoData";

// The canvas is WebGL, which jsdom lacks; the stand-in hands the test the
// callbacks the real canvas calls on a click.
const canvasProps = vi.hoisted(() => ({
  current: null as null | { onPick: (id: string | null) => void },
  /** Each `frame` call the page made: the ids, then the node to keep in view. */
  frames: [] as [readonly string[], string][],
}));
const loadBoard = vi.fn<(s: AbortSignal) => Promise<BoardData>>();
vi.mock("./protoData", async (orig) => ({
  ...(await orig<typeof import("./protoData")>()),
  loadBoard: (s: AbortSignal) => loadBoard(s),
}));
vi.mock("./ProtoCanvas", async (orig) => ({
  ...(await orig<typeof import("./ProtoCanvas")>()),
  ProtoCanvas: forwardRef<
    import("./ProtoCanvas").ProtoCanvasHandle,
    { onPick: (id: string | null) => void }
  >(function Stub(props, ref) {
    canvasProps.current = props;
    useImperativeHandle(ref, () => ({
      screenOf: () => null,
      screenOfMany: () => new Map(),
      footprints: () => [],
      size: () => ({ w: 800, h: 600 }),
      frame: (ids, focus) => {
        canvasProps.frames.push([ids, focus]);
      },
      reveal: () => {},
      fit: () => {},
    }));
    return <div data-testid="canvas-stub" />;
  }),
}));
vi.mock("@/modules/theme", () => ({
  useTheme: () => ({ resolvedMode: "light", setMode: () => {} }),
}));
vi.mock("./themeColors", async (orig) => {
  const real = await orig<typeof import("./themeColors")>();
  const grey = [0.5, 0.5, 0.5, 1];
  const hues = ["blue", "magenta", "yellow", "green", "cyan", "red"];
  return {
    ...real,
    useProtoColors: () => ({
      mode: "light",
      background: [1, 1, 1, 1],
      foreground: [0, 0, 0, 1],
      muted: grey,
      primary: grey,
      hue: Object.fromEntries(hues.map((h) => [h, "#888888"])),
      hueRgba: Object.fromEntries(hues.map((h) => [h, grey])),
      other: grey,
    }),
  };
});

const { GraphProtoPage } = await import("./GraphProtoPage");

afterEach(() => {
  cleanup();
  loadBoard.mockReset();
  canvasProps.current = null;
  canvasProps.frames = [];
});

/** Two decisions, `h1` and `h2`, each shaping the same 45 others. */
function board(): BoardData {
  const leaves = Array.from({ length: 45 }, (_, i) => `l${i}`);
  const ids = ["h1", "h2", ...leaves];
  const view: GraphView = {
    nodes: ids.map((id) => ({
      id,
      name: id,
      kind: "none",
      has_children: false,
      enriched: false,
    })),
    edges: leaves.flatMap((l) =>
      ["h1", "h2"].map((h) => ({
        from: l,
        to: h,
        edge_family: "depends_on",
        relation_kind: "shaped by",
      })),
    ),
    node_total: ids.length,
    edge_total: leaves.length * 2,
    truncated: false,
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 0,
      edges_dangling_unresolved: 0,
    },
    concept_groups: [],
  };
  const node = (id: string): BoardNode => ({
    id,
    ident: id.toUpperCase(),
    title: `${id.toUpperCase()} · Decision ${id}`,
    section: null,
    question: null,
    needs_you: false,
    answered: false,
    unblocks: [],
    in_short: null,
    options: [],
  });
  return {
    graph: toGraphology(view),
    source: "board.json",
    node: new Map(ids.map((id) => [id, node(id)])),
    sections: new Map(),
    leftOut: [],
  };
}

async function open() {
  loadBoard.mockResolvedValue(board());
  render(<GraphProtoPage />);
  await screen.findByTestId("canvas-stub");
}

describe("GraphProtoPage", () => {
  // The prototype offers one Flow layout, with no layout choice to make.
  it("offers one Flow layout and never names ELK", async () => {
    await open();
    expect(screen.queryByText(/ELK/)).toBeNull();
    expect(screen.queryByText("Layout")).toBeNull();
    expect(screen.getByRole("radio", { name: "Flow" })).toBeTruthy();
  });

  // Drawn over the canvas, the legend would hide a Flow box, a Graph name
  // and, at 390 px, the Fit button itself.
  it("keeps the legend and Fit off the canvas, so nothing is drawn under them", async () => {
    await open();
    const graph = screen.getByRole("application");
    expect(within(graph).queryByRole("button", { name: "Fit" })).toBeNull();
    expect(within(graph).queryByText(/lines drawn/)).toBeNull();
    expect(screen.getByRole("button", { name: "Fit" })).toBeTruthy();
    expect(screen.getByText(/lines drawn/)).toBeTruthy();
  });

  // "Show all" is a choice about one node; carried to the next, it would
  // show thousands of rows nobody asked for.
  it("starts each new pin's lists short again", async () => {
    await open();
    act(() => canvasProps.current?.onPick("h1"));
    fireEvent.click(screen.getByRole("button", { name: /Show all 45/ }));
    expect(screen.queryByRole("button", { name: /Show all/ })).toBeNull();
    act(() => canvasProps.current?.onPick("h2"));
    expect(screen.getByRole("button", { name: /Show all 45/ })).toBeTruthy();
  });

  // On a narrow screen the strip wraps; a key on one line and what it does
  // on the next reads as two unrelated things.
  it("keeps each key with what it does when the key strip wraps", async () => {
    await open();
    const keys = screen.getByTestId("gp-keys");
    const pairs: [string[], string][] = [
      [["←", "→"], "level"],
      [["↑", "↓"], "node"],
      [["Enter"], "pin"],
      [["Esc"], "unpin"],
    ];
    for (const [ks, label] of pairs) {
      const group = within(keys).getByText(label, { exact: true });
      expect(group.parentElement).toBe(keys);
      expect(group.textContent?.replace(/\s+/g, " ").trim()).toBe(
        `${ks.join(" ")} ${label}`,
      );
      expect(group.className).toContain("whitespace-nowrap");
    }
  });

  // The canvas leaves context names out of a chain's frame; told which node
  // was pinned, it keeps that one in view even when it is such a name.
  it("tells the canvas which node was pinned when it frames the chain", async () => {
    await open();
    fireEvent.click(screen.getByRole("radio", { name: "Graph" }));
    act(() => canvasProps.current?.onPick("h1"));
    const last = canvasProps.frames[canvasProps.frames.length - 1];
    expect(last?.[1]).toBe("h1");
    expect(last?.[0]).toContain("h1");
  });
});
