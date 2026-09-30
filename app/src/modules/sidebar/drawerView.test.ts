import { describe, expect, it } from "vitest";
import { drawerView } from "./drawerView";

const panels = [
  { id: "explorer" },
  { id: "source-control" },
  { id: "graph" },
  { id: "board" },
];

describe("the phone drawer's view", () => {
  it("shows a secondary panel once it is picked, though the primary has one", () => {
    expect(drawerView("board", panels, "explorer", null)).toBe("board");
    expect(drawerView("graph", panels, "explorer", "board")).toBe("graph");
  });

  it("follows the docks before anything is picked", () => {
    expect(drawerView(null, panels, "explorer", "board")).toBe("explorer");
    expect(drawerView(null, panels, null, "board")).toBe("board");
    expect(drawerView(null, panels, null, null)).toBeNull();
  });

  it("drops a pick whose panel is no longer declared", () => {
    expect(drawerView("gone", panels, "explorer", null)).toBe("explorer");
  });

  // The phone's drawer leaves the board out; a dock showing it must not leave
  // the drawer naming a panel it cannot draw.
  it("passes over a dock's view the drawer does not list", () => {
    const listed = [{ id: "explorer" }, { id: "source-control" }];
    expect(drawerView(null, listed, "board", "source-control")).toBe(
      "source-control",
    );
    expect(drawerView(null, listed, null, "board")).toBeNull();
  });
});
