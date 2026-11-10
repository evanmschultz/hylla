// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { REPLAY_RING_KEY } from "./replayRing";
import { answerIpc, freshStore } from "./store.test-support";

afterEach(() => {
  clearMocks();
  vi.unstubAllEnvs();
  vi.resetModules();
});

/**
 * The real preference store, hydrated from desktop settings rows holding a
 * value Hylla does not know for each of three settings, over Tauri's IPC.
 * Its writes reach every window through Tauri's own event mock.
 */
async function hydratedWithUnknownValues() {
  answerIpc({
    desktop: {
      "updates.mode": "sometimes",
      [REPLAY_RING_KEY]: -1,
      "phone.text_size_max": "huge",
    },
    files: {},
  });
  const store = await freshStore("desktop");
  const { usePreferencesStore } = await import("./preferences");
  await usePreferencesStore.getState().init();
  return { store, prefs: usePreferencesStore };
}

describe("the clock preference", () => {
  it("defaults to 24-hour and persists the selected clock", async () => {
    answerIpc({ desktop: {}, files: {} });
    const store = await freshStore("desktop");
    expect((await store.loadPreferences()).clockFormat).toBe("24");
    await store.setClockFormat("12");
    expect((await store.loadPreferences()).clockFormat).toBe("12");
    await store.setClockFormat("24");
    expect((await store.loadPreferences()).clockFormat).toBe("24");
  });
});

describe("a stored value Hylla does not know", () => {
  it("stops being shown once a known update value is written", async () => {
    const { store, prefs } = await hydratedWithUnknownValues();
    expect(prefs.getState().updateFaults.updateMode).toBeTruthy();
    await store.setUpdatePref("updateMode", "auto");
    await vi.waitFor(() => expect(prefs.getState().updateFaults).toEqual({}));
  });

  it("stops being shown once a replay ring size is written", async () => {
    const { store, prefs } = await hydratedWithUnknownValues();
    expect(prefs.getState().terminalReplayRingFault).toBeTruthy();
    await store.setTerminalReplayRingBytes(4 * 1024 * 1024);
    await vi.waitFor(() =>
      expect(prefs.getState()).toMatchObject({
        terminalReplayRingFault: null,
        terminalReplayRingBytes: 4 * 1024 * 1024,
      }),
    );
  });

  it("stops being shown once a largest text size is written", async () => {
    const { store, prefs } = await hydratedWithUnknownValues();
    expect(prefs.getState().phoneTextSizeMaxFault).toBeTruthy();
    await store.setPhoneTextSizeMax("accessibility-large");
    await vi.waitFor(() =>
      expect(prefs.getState()).toMatchObject({
        phoneTextSizeMaxFault: null,
        phoneTextSizeMax: "accessibility-large",
      }),
    );
  });
});
