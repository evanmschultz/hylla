import { describe, expect, it } from "vitest";
import { movePanel, resolveSidebarLayout } from "./layout";
import type { SidebarGroupId, SidebarPanel } from "./types";

function panel(id: string, group: SidebarGroupId): SidebarPanel {
  return {
    id,
    label: id,
    icon: [] as unknown as SidebarPanel["icon"],
    group,
    render: () => null,
  };
}

const REGISTRY: SidebarPanel[] = [
  panel("explorer", "primary"),
  panel("source-control", "primary"),
  panel("graph", "secondary"),
  panel("board", "secondary"),
];

describe("the sidebar declaration decides, the registry only answers", () => {
  it("seeds every registered panel when nothing is declared", () => {
    const { layout, dropped } = resolveSidebarLayout({}, REGISTRY);
    expect(layout.groups.primary).toEqual(["explorer", "source-control"]);
    expect(layout.groups.secondary).toEqual(["graph", "board"]);
    expect(layout.primarySide).toBe("left");
    expect(dropped).toEqual([]);
  });

  it("puts a panel where the declaration says, not where the registry seeds it", () => {
    const { layout } = resolveSidebarLayout(
      { groups: { primary: ["graph", "explorer"], secondary: ["board"] } },
      REGISTRY,
    );
    // Declared order first, then whatever the declaration never mentioned —
    // source-control seeds to primary, so adding a registry row is enough.
    expect(layout.groups.primary).toEqual([
      "graph",
      "explorer",
      "source-control",
    ]);
    expect(layout.groups.secondary).toEqual(["board"]);
  });

  it("honours a declared side and refuses a bad one instead of crashing", () => {
    expect(
      resolveSidebarLayout({ primarySide: "right" }, REGISTRY).layout
        .primarySide,
    ).toBe("right");
    expect(
      resolveSidebarLayout({ primarySide: "sideways" }, REGISTRY).layout
        .primarySide,
    ).toBe("left");
  });

  it("drops an id no registry row answers, and reports it", () => {
    const { layout, dropped } = resolveSidebarLayout(
      { groups: { primary: ["explorer", "a-panel-that-left"], secondary: [] } },
      REGISTRY,
    );
    expect(dropped).toEqual(["a-panel-that-left"]);
    expect(layout.groups.primary).not.toContain("a-panel-that-left");
    expect(layout.groups.primary).toContain("explorer");
  });

  it("falls back to the first panel when the showing one was dropped", () => {
    const { layout } = resolveSidebarLayout(
      {
        groups: { primary: ["explorer"], secondary: [] },
        active: { primary: "gone" },
      },
      REGISTRY,
    );
    expect(layout.active.primary).toBe("explorer");
  });

  it("keeps a folded sidebar folded", () => {
    const { layout } = resolveSidebarLayout(
      { active: { secondary: null } },
      REGISTRY,
    );
    expect(layout.active.secondary).toBeNull();
    expect(layout.groups.secondary).toEqual(["graph", "board"]);
  });

  it("never lists one panel in both sidebars", () => {
    const { layout } = resolveSidebarLayout(
      { groups: { primary: ["graph"], secondary: ["graph", "board"] } },
      REGISTRY,
    );
    expect(layout.groups.primary).toContain("graph");
    expect(layout.groups.secondary).not.toContain("graph");
  });

  it("moves a panel between sidebars and shows it where it lands", () => {
    const { layout } = resolveSidebarLayout({}, REGISTRY);
    const moved = movePanel(layout, "graph", "primary", 0);
    expect(moved.groups.primary).toEqual([
      "graph",
      "explorer",
      "source-control",
    ]);
    expect(moved.groups.secondary).toEqual(["board"]);
    expect(moved.active.primary).toBe("graph");
    expect(moved.active.secondary).toBe("board");
  });
});
