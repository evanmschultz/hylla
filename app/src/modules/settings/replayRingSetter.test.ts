import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  InvalidReplayRing,
  REPLAY_RING_KEY,
  REPLAY_RING_MIN,
} from "./replayRing";

const written = vi.hoisted(() => ({ keys: [] as [string, unknown][] }));
const emitted = vi.hoisted(() => ({ events: [] as unknown[] }));

vi.mock("@tauri-apps/plugin-store", () => ({
  LazyStore: class {
    async set(key: string, value: unknown) {
      written.keys.push([key, value]);
    }
    async save() {}
    async entries() {
      return [];
    }
    async onChange() {
      return () => {};
    }
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async (_: string, payload: unknown) => {
    emitted.events.push(payload);
  },
  listen: async () => () => {},
}));

beforeEach(() => {
  written.keys = [];
  emitted.events = [];
});

describe("saving the terminal's replay ring size", () => {
  it("stores a size the desktop can open with", async () => {
    const store = await import("./store");
    await store.setTerminalReplayRingBytes(262_144);
    expect(written.keys).toEqual([[REPLAY_RING_KEY, 262_144]]);
  });

  it("throws on a size the desktop would refuse, and stores nothing", async () => {
    const store = await import("./store");
    for (const bad of [0, -1, 1.5, REPLAY_RING_MIN - 1]) {
      await expect(store.setTerminalReplayRingBytes(bad)).rejects.toThrow(
        InvalidReplayRing,
      );
    }
    expect(written.keys).toEqual([]);
    expect(emitted.events).toEqual([]);
  });
});
