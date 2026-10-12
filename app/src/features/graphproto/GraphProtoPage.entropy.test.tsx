// @vitest-environment jsdom

import { toGraphology } from "@/features/graph/toGraphology";
import type { GraphView } from "@/lib/hylla/types";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { forwardRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BoardData, CodeData } from "./protoData";

// The entropy pass found the Code tab fetching and rebuilding its whole graph
// (9 MB, 49k nodes) on every return to it. The loaders stand in at the module
// boundary so the test counts calls; the canvas is WebGL, which jsdom lacks.
const loadBoard = vi.fn<(s: AbortSignal) => Promise<BoardData>>();
const loadCode = vi.fn<(s: AbortSignal) => Promise<CodeData>>();
vi.mock("./protoData", async (orig) => ({
  ...(await orig<typeof import("./protoData")>()),
  loadBoard: (s: AbortSignal) => loadBoard(s),
  loadCode: (s: AbortSignal) => loadCode(s),
}));
vi.mock("./ProtoCanvas", async (orig) => ({
  ...(await orig<typeof import("./ProtoCanvas")>()),
  ProtoCanvas: forwardRef(function Stub() {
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
  loadCode.mockReset();
});

function view(ids: string[]): GraphView {
  return {
    nodes: ids.map((id) => ({
      id,
      name: id,
      kind: "function",
      has_children: false,
      enriched: false,
    })),
    edges: [],
    node_total: ids.length,
    edge_total: 0,
    truncated: false,
    excluded: {
      nodes: 0,
      nodes_by_kind: {},
      edges_dangling_filtered: 0,
      edges_dangling_unresolved: 0,
    },
    concept_groups: [],
  };
}

const board: BoardData = {
  graph: toGraphology(view(["f1"])),
  source: "board.json",
  node: new Map([
    [
      "f1",
      {
        id: "f1",
        ident: "F1",
        title: "F1 · A decision",
        section: null,
        question: null,
        needs_you: false,
        answered: false,
        unblocks: [],
        in_short: null,
        options: [],
      },
    ],
  ]),
  sections: new Map(),
  leftOut: [],
};

const code: CodeData = {
  graph: toGraphology(view(["a", "b"])),
  origin: "graphify",
  source: "graph.json",
  commit: null,
  area: new Map(),
  file: new Map(),
  leftOut: [],
};

describe("GraphProtoPage: a careless reader flipping tabs", () => {
  it("loads the code graph once, however often the reader goes back to Code", async () => {
    loadBoard.mockResolvedValue(board);
    loadCode.mockResolvedValue(code);
    render(<GraphProtoPage />);
    await screen.findByTestId("canvas-stub");

    for (let i = 0; i < 3; i++) {
      fireEvent.click(screen.getByRole("radio", { name: "Code" }));
      await screen.findByTestId("gp-code-origin");
      fireEvent.click(screen.getByRole("radio", { name: "Board" }));
      await waitFor(() =>
        expect(screen.queryByTestId("gp-code-origin")).toBeNull(),
      );
    }
    fireEvent.click(screen.getByRole("radio", { name: "Code" }));
    await screen.findByTestId("gp-code-origin");

    expect(loadCode).toHaveBeenCalledTimes(1);
  });
});
