import type { Tab } from "@/modules/tabs/lib/useTabs";
import { describe, expect, it } from "vitest";
import { selectLiveTerminals } from "./liveTerminals";

function term(id: number, over: Partial<Tab> = {}): Tab {
  return {
    id,
    kind: "terminal",
    spaceId: "s1",
    title: "shell",
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
    ...over,
  } as Tab;
}

describe("selectLiveTerminals", () => {
  // A tab not yet shown is still a terminal: its shell starts with the tab, so
  // every paired phone lists it and the tab carries its full name (DL-656).
  it("mounts a terminal tab never shown, so its shell starts at once", () => {
    const tabs: Tab[] = [
      term(1, { cold: true }),
      term(2),
      term(3, { cold: true }),
    ];
    const live = selectLiveTerminals(tabs);
    expect(live.map((t) => t.id)).toEqual([1, 2, 3]);
  });

  // The desktop terminal it mirrors already runs and is listed everywhere.
  it("leaves a cold tab mirroring a desktop terminal unattached until shown", () => {
    const remote = { connection: {}, sessionId: 4, shellPid: 400 };
    const tabs = [
      term(1, { cold: true, remote } as Partial<Tab>),
      term(2, { remote } as Partial<Tab>),
    ];
    expect(selectLiveTerminals(tabs).map((t) => t.id)).toEqual([2]);
  });

  it("keeps warm terminals across spaces and ignores non-terminal kinds", () => {
    const tabs: Tab[] = [
      term(1, { spaceId: "a" }),
      term(2, { spaceId: "b" }),
      {
        id: 3,
        kind: "editor",
        spaceId: "a",
        title: "x",
        path: "/x.ts",
        dirty: false,
        preview: false,
      },
    ];
    expect(selectLiveTerminals(tabs).map((t) => t.id)).toEqual([1, 2]);
  });
});
