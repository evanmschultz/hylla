// @vitest-environment jsdom

import { describe, expect, it, vi } from "vitest";

/** The desktop's event bus, as Tauri's `listen` hands a page its events. */
const bus = vi.hoisted(() => ({
  heard: new Map<string, (e: { payload: unknown }) => void>(),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, handler: (e: { payload: unknown }) => void) => {
    bus.heard.set(event, handler);
    return () => bus.heard.delete(event);
  },
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ label: "main" }),
}));

const { hearOpenedElsewhere, OPENED_EVENT, takeOpenedElsewhere } = await import(
  "./openedElsewhere"
);

// F1, DL-653 item 1: a terminal a phone starts reaches the desktop page as
// an event. One that opens while the page restores its tabs, before anything
// takes them, is kept for the taker rather than missed; later ones go to it
// as they open.
describe("terminals opened elsewhere", () => {
  it("keeps one heard before a taker comes, then hands each on as it opens", async () => {
    await hearOpenedElsewhere();
    const say = bus.heard.get(OPENED_EVENT);
    if (say === undefined) throw new Error("nothing listens for the event");
    say({ payload: { id: 7, shellPid: 700 } });

    const taken: unknown[] = [];
    const stop = takeOpenedElsewhere((opened) => taken.push(opened));
    say({ payload: { id: 8, shellPid: 800 } });
    stop();
    say({ payload: { id: 9, shellPid: 900 } });

    expect(taken).toEqual([
      { id: 7, shellPid: 700 },
      { id: 8, shellPid: 800 },
    ]);
  });
});
