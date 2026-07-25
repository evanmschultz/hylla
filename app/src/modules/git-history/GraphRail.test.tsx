import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { GraphRail } from "./GraphRail";
import type { GraphRow } from "./lib/graph";

describe("GraphRail", () => {
  it("keeps its SVG decorative, nonfocusable, and tooltip-free", () => {
    const row: GraphRow = {
      sha: "abc123",
      lane: 0,
      nodeColor: "#60a5fa",
      laneCount: 1,
      topEdges: [],
      bottomEdges: [],
    };

    const markup = renderToStaticMarkup(
      <GraphRail row={row} rowHeight={24} maxLaneCount={1} />,
    );

    expect(markup).toContain('aria-hidden="true"');
    expect(markup).toContain('focusable="false"');
    expect(markup).not.toContain("<title");
  });
});
