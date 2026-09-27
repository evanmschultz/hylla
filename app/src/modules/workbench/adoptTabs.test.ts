import { describe, expect, it } from "vitest";
import { adoptFeatureTabs } from "./adoptTabs";

const KINDS = ["graph", "kanban"] as const;

describe("adoptFeatureTabs", () => {
  it("is null with no board or graph tab", () => {
    expect(
      adoptFeatureTabs([{ id: 1, kind: "terminal", spaceId: "a" }], KINDS),
    ).toBeNull();
  });

  it("opens each kind once and closes every such tab", () => {
    expect(
      adoptFeatureTabs(
        [
          { id: 1, kind: "terminal", spaceId: "a" },
          { id: 2, kind: "kanban", spaceId: "a" },
          { id: 3, kind: "graph", spaceId: "b" },
          { id: 4, kind: "terminal", spaceId: "b" },
          { id: 5, kind: "kanban", spaceId: "b" },
        ],
        KINDS,
      ),
    ).toEqual({ kinds: ["kanban", "graph"], close: [2, 3, 5], shellsFor: [] });
  });

  /**
   * A space's last tab cannot close. Were the board the only tab, closing it
   * would silently fail and leave the board a tab AND a view.
   */
  it("gives a shell to a space whose only tabs are boards or graphs", () => {
    expect(
      adoptFeatureTabs(
        [
          { id: 1, kind: "kanban", spaceId: "a" },
          { id: 2, kind: "graph", spaceId: "a" },
          { id: 3, kind: "terminal", spaceId: "b" },
          { id: 4, kind: "kanban", spaceId: "b" },
        ],
        KINDS,
      )?.shellsFor,
    ).toEqual(["a"]);
  });
});
