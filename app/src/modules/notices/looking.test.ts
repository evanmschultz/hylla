import type { Tab } from "@/modules/tabs";
import { describe, expect, it } from "vitest";
import { lookingAt } from "./looking";

const tabs = [
  {
    id: 2,
    kind: "terminal",
    title: "api",
    spaceId: "a",
    paneTree: {
      kind: "split",
      id: 4,
      dir: "row",
      children: [
        { kind: "leaf", id: 5 },
        { kind: "leaf", id: 6 },
      ],
    },
    activeLeafId: 5,
  },
  { id: 3, kind: "kanban", title: "Board", spaceId: "a" },
] as unknown as Tab[];

describe("lookingAt", () => {
  it("says the person looks only at the shown tab's focused pane in the space he is in", () => {
    const cases: {
      name: string;
      activeId: number;
      activeSpaceId: string;
      tabId: number;
      leafId?: number;
      want: boolean;
    }[] = [
      {
        name: "same tab, pane and space",
        activeId: 2,
        activeSpaceId: "a",
        tabId: 2,
        leafId: 5,
        want: true,
      },
      {
        name: "same tab with no pane asked",
        activeId: 3,
        activeSpaceId: "a",
        tabId: 3,
        want: true,
      },
      {
        name: "other space, as after a switch to an empty one",
        activeId: 2,
        activeSpaceId: "b",
        tabId: 2,
        leafId: 5,
        want: false,
      },
      {
        name: "same tab, other pane of a split",
        activeId: 2,
        activeSpaceId: "a",
        tabId: 2,
        leafId: 6,
        want: false,
      },
      {
        name: "other tab",
        activeId: 3,
        activeSpaceId: "a",
        tabId: 2,
        leafId: 5,
        want: false,
      },
      {
        name: "unknown tab",
        activeId: 9,
        activeSpaceId: "a",
        tabId: 9,
        want: false,
      },
      {
        name: "a pane asked of a tab with no panes",
        activeId: 3,
        activeSpaceId: "a",
        tabId: 3,
        leafId: 5,
        want: false,
      },
    ];
    for (const c of cases) {
      const got = lookingAt(
        { tabs, activeId: c.activeId, activeSpaceId: c.activeSpaceId },
        c.tabId,
        c.leafId,
      );
      expect(got, c.name).toBe(c.want);
    }
  });
});
