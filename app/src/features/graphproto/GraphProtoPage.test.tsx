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
import { forwardRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BoardNode } from "./compact";
import type { BoardData } from "./protoData";

// The canvas is WebGL, which jsdom lacks; the stand-in hands the test the
// callbacks the real canvas calls on a click.
const canvasProps = vi.hoisted(() => ({
  current: null as null | { onPick: (id: string | null) => void },
}));
const loadBoard = vi.fn<(s: AbortSignal) => Promise<BoardData>>();
vi.mock("./protoData", async (orig) => ({
  ...(await orig<typeof import("./protoData")>()),
  loadBoard: (s: AbortSignal) => loadBoard(s),
}));
vi.mock("./ProtoCanvas", async (orig) => ({
  ...(await orig<typeof import("./ProtoCanvas")>()),
  ProtoCanvas: forwardRef(function Stub(props: {
    onPick: (id: string | null) => void;
  }) {
    canvasProps.current = props;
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
  // DL-616 item 2: no ELK layout, option or comparison.
  it("offers one Flow layout and never names ELK", async () => {
    await open();
    expect(screen.queryByText(/ELK/)).toBeNull();
    expect(screen.queryByText("Layout")).toBeNull();
    expect(screen.getByRole("radio", { name: "Flow" })).toBeTruthy();
  });

  // Drawn over the canvas, the legend hid the top Flow box, a Graph name and,
  // at 390 px, the Fit button itself.
  it("keeps the legend and Fit off the canvas, so nothing is drawn under them", async () => {
    await open();
    const graph = screen.getByRole("application");
    expect(within(graph).queryByRole("button", { name: "Fit" })).toBeNull();
    expect(within(graph).queryByText(/lines drawn/)).toBeNull();
    expect(screen.getByRole("button", { name: "Fit" })).toBeTruthy();
    expect(screen.getByText(/lines drawn/)).toBeTruthy();
  });

  // "Show all" on one pin stayed on for the next, showing thousands of rows.
  it("starts each new pin's lists short again", async () => {
    await open();
    act(() => canvasProps.current?.onPick("h1"));
    fireEvent.click(screen.getByRole("button", { name: /Show all 45/ }));
    expect(screen.queryByRole("button", { name: /Show all/ })).toBeNull();
    act(() => canvasProps.current?.onPick("h2"));
    expect(screen.getByRole("button", { name: /Show all 45/ })).toBeTruthy();
  });
});
