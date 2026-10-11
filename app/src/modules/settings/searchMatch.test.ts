// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { answerIpc, freshStore, writes } from "./store.test-support";

const KEY = "explorerSearchMatch";

afterEach(() => {
  clearMocks();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
  vi.resetModules();
});

// DL-521 item 5: fuzzy by default; a setting chooses consecutive.
describe.each([
  "mobile",
  "desktop",
] as const)("file search matching, %s build", (build) => {
  it("is fuzzy for a person who never touched it", async () => {
    answerIpc({ desktop: {}, files: {} });
    const store = await freshStore(build);
    expect(store.DEFAULT_PREFERENCES.explorerSearchMatch).toBe("fuzzy");
    expect((await store.loadPreferences()).explorerSearchMatch).toBe("fuzzy");
  });

  it("stays consecutive after a relaunch once chosen, and writes only its key", async () => {
    const disk = { desktop: {}, files: {} };
    const calls = answerIpc(disk);
    const first = await freshStore(build);
    await first.setExplorerSearchMatch("consecutive");
    expect(writes(calls)).toEqual([[KEY, "consecutive"]]);

    const relaunched = await freshStore(build);
    expect((await relaunched.loadPreferences()).explorerSearchMatch).toBe(
      "consecutive",
    );
  });

  it("refuses a way it does not know, and stores nothing", async () => {
    const calls = answerIpc({ desktop: {}, files: {} });
    const store = await freshStore(build);
    await expect(
      store.setExplorerSearchMatch("exact" as never),
    ).rejects.toThrow(/exact/);
    expect(writes(calls)).toEqual([]);
  });

  it("says so when the stored way is unknown, and searches fuzzy", async () => {
    answerIpc({
      desktop: { [KEY]: "exact" },
      files: { "hylla-settings.json": { [KEY]: "exact" } },
    });
    const said = vi.spyOn(console, "error").mockImplementation(() => {});
    const store = await freshStore(build);
    expect((await store.loadPreferences()).explorerSearchMatch).toBe("fuzzy");
    expect(said.mock.calls.flat().join(" ")).toMatch(
      /explorerSearchMatch.*exact/,
    );
  });
});
