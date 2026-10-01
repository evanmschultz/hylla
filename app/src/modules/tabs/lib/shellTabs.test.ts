import { describe, expect, it } from "vitest";
import { tabMirroring } from "./shellTabs";
import type { Tab } from "./useTabs";

const mirror = (id: number, sessionId: number, shellPid?: number) =>
  ({
    id,
    kind: "terminal",
    spaceId: "s",
    title: `desktop ${sessionId}`,
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
    remote: { connection: {}, sessionId, shellPid },
  }) as unknown as Tab;

const own = (id: number) =>
  ({
    id,
    kind: "terminal",
    spaceId: "s",
    title: "shell",
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
  }) as unknown as Tab;

describe("which tab already mirrors a desktop shell", () => {
  it("finds the tab on the same session and process", () => {
    const tabs = [own(1), mirror(2, 7, 4242), mirror(3, 8, 4300)];
    expect(tabMirroring(tabs, { sessionId: 8, shellPid: 4300 })?.id).toBe(3);
  });

  it("never takes the phone's own shell for a mirror", () => {
    expect(tabMirroring([own(1)], { sessionId: 1 })).toBeNull();
  });

  it("holds a reused number with another process to be another shell", () => {
    const tabs = [mirror(2, 7, 4242)];
    expect(tabMirroring(tabs, { sessionId: 7, shellPid: 9999 })).toBeNull();
  });

  it("goes by the number where either side never learned the process", () => {
    expect(
      tabMirroring([mirror(2, 7)], { sessionId: 7, shellPid: 4242 })?.id,
    ).toBe(2);
    expect(tabMirroring([mirror(2, 7, 4242)], { sessionId: 7 })?.id).toBe(2);
  });
});
