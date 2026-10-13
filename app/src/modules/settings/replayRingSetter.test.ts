// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { REPLAY_RING_KEY, REPLAY_RING_MIN } from "./replayRing";
import { answerIpc, freshStore, writes } from "./store.test-support";

afterEach(() => {
  clearMocks();
  vi.unstubAllEnvs();
  vi.resetModules();
});

/** The real desktop store over Tauri's IPC, and what every window hears. */
async function desktopStore() {
  const calls = answerIpc({ desktop: {}, files: {} });
  const store = await freshStore("desktop");
  const heard: [string, unknown][] = [];
  await store.onPreferencesChange((k, v) => heard.push([k, v]));
  return { store, calls, heard };
}

describe("saving the terminal's replay ring size", () => {
  it("stores a size the desktop can open with", async () => {
    const { store, calls, heard } = await desktopStore();
    await store.setTerminalReplayRingBytes(262_144);
    const sets = calls.filter((c) => c.cmd === "hylla_app_store_set");
    expect(sets.map((c) => c.args.store)).toEqual(["settings"]);
    expect(writes(calls)).toEqual([[REPLAY_RING_KEY, 262_144]]);
    await vi.waitFor(() =>
      expect(heard).toEqual([["terminalReplayRingBytes", 262_144]]),
    );
  });

  it("throws on a size the desktop would refuse, and stores nothing", async () => {
    const { store, calls, heard } = await desktopStore();
    // The class the fresh store throws, loaded with it.
    const { InvalidReplayRing } = await import("./replayRing");
    for (const bad of [0, -1, 1.5, REPLAY_RING_MIN - 1]) {
      await expect(store.setTerminalReplayRingBytes(bad)).rejects.toThrow(
        InvalidReplayRing,
      );
    }
    expect(writes(calls)).toEqual([]);
    await new Promise((r) => setTimeout(r, 0));
    expect(heard).toEqual([]);
  });
});
