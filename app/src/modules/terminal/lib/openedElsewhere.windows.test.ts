// @vitest-environment jsdom

import { describe, expect, it, vi } from "vitest";

/**
 * The desktop's event bus as every open window hears it: Tauri's global
 * `listen` hands an event to every window, whatever window it was meant for.
 */
const bus = vi.hoisted(() => ({
  windows: [] as ((e: { payload: unknown }) => void)[],
  label: "main",
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (
    _event: string,
    handler: (e: { payload: unknown }) => void,
  ) => {
    bus.windows.push(handler);
    return () => {};
  },
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ label: bus.label }),
}));

/** One window's page: its own copy of the module, under its own label. */
async function windowPage(label: string) {
  vi.resetModules();
  bus.label = label;
  const page = await import("./openedElsewhere");
  await page.hearOpenedElsewhere();
  return page;
}

// F1, DL-653 item 1: two windows hearing the same terminal open must not both
// make it a tab, since the second to bind it takes the first's output.
describe("a terminal opened elsewhere, with two windows open", () => {
  it("becomes a tab in exactly one window", async () => {
    const main = await windowPage("main");
    const other = await windowPage("second");
    const adopted: string[] = [];
    main.takeOpenedElsewhere(() => adopted.push("main"));
    other.takeOpenedElsewhere(() => adopted.push("second"));

    for (const say of bus.windows) say({ payload: { id: 4, shellPid: 400 } });

    expect(adopted).toEqual(["main"]);
  });
});
