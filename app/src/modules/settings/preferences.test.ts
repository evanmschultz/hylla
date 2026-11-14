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

describe("settings saved by an older build", () => {
  it("load whole, without a fault, past the chat's keys, and keep them stored", async () => {
    const old = {
      defaultModelId: "claude-sonnet-4-5",
      customInstructions: "Be brief.",
      autocompleteEnabled: true,
      lmstudioBaseURL: "http://127.0.0.1:1234/v1",
      openaiCompatibleBaseURL: "http://127.0.0.1:8080/v1",
      customEndpoints: [
        { id: "ep1", name: "Local", baseURL: "x", modelId: "y" },
      ],
      favoriteModelIds: ["claude-sonnet-4-5"],
      sttProvider: "groq",
    };
    const disk = { desktop: { ...old, fontSize: 18 }, files: {} };
    answerIpc(disk);
    const said = [
      vi.spyOn(console, "error").mockImplementation(() => {}),
      vi.spyOn(console, "warn").mockImplementation(() => {}),
    ];
    await freshStore("desktop");
    const { usePreferencesStore } = await import("./preferences");
    await usePreferencesStore.getState().init();
    const prefs = usePreferencesStore.getState();
    expect(prefs.hydrated).toBe(true);
    expect(prefs.fontSize).toBe(18);
    expect(Object.keys(old).filter((k) => k in prefs)).toEqual([]);
    expect(said.flatMap((s) => s.mock.calls)).toEqual([]);
    // Nothing is erased: the rows stay as the older build left them.
    expect(disk.desktop).toMatchObject(old);
    for (const s of said) s.mockRestore();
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
