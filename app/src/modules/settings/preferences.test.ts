import { beforeEach, describe, expect, it, vi } from "vitest";

type OnChange = (key: string, value: unknown) => void;
const store = vi.hoisted(() => ({ onChange: null as OnChange | null }));

vi.mock("./store", async (importOriginal) => {
  const real = await importOriginal<typeof import("./store")>();
  return {
    DEFAULT_PREFERENCES: real.DEFAULT_PREFERENCES,
    loadPreferences: async () => ({
      ...real.DEFAULT_PREFERENCES,
      updateFaults: { updateMode: 'updates.mode is "sometimes".' },
      terminalReplayRingFault: "terminal.replay_ring_bytes is -1.",
      phoneTextSizeMaxFault: 'phone.text_size_max is "huge".',
    }),
    onPreferencesChange: async (fn: OnChange) => {
      store.onChange = fn;
      return () => {};
    },
  };
});

import { usePreferencesStore } from "./preferences";

beforeEach(async () => {
  await usePreferencesStore.getState().init();
});

describe("a stored value Hylla does not know", () => {
  it("stops being shown once a known update value is written", () => {
    expect(usePreferencesStore.getState().updateFaults.updateMode).toBeTruthy();
    store.onChange?.("updateMode", "auto");
    expect(usePreferencesStore.getState().updateFaults).toEqual({});
  });

  it("stops being shown once a replay ring size is written", () => {
    expect(usePreferencesStore.getState().terminalReplayRingFault).toBeTruthy();
    store.onChange?.("terminalReplayRingBytes", 4 * 1024 * 1024);
    expect(usePreferencesStore.getState()).toMatchObject({
      terminalReplayRingFault: null,
      terminalReplayRingBytes: 4 * 1024 * 1024,
    });
  });

  it("stops being shown once a largest text size is written", () => {
    expect(usePreferencesStore.getState().phoneTextSizeMaxFault).toBeTruthy();
    store.onChange?.("phoneTextSizeMax", "accessibility-large");
    expect(usePreferencesStore.getState()).toMatchObject({
      phoneTextSizeMaxFault: null,
      phoneTextSizeMax: "accessibility-large",
    });
  });
});
