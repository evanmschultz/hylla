// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { answerIpc, freshStore, writes } from "./store.test-support";

afterEach(() => {
  clearMocks();
  vi.unstubAllEnvs();
  vi.resetModules();
});

/** The real phone store over its own settings file holding `rows`. */
async function phoneStore(rows: Record<string, unknown> = {}) {
  const calls = answerIpc({
    desktop: {},
    files: { "hylla-settings.json": { fontSettingsVersion: 1, ...rows } },
  });
  const store = await freshStore("mobile");
  return { store, written: () => writes(calls) };
}

describe("the phone's largest text size is a stored setting", () => {
  it("ships at extra-extra-extra-large", async () => {
    const { store } = await phoneStore();
    expect(store.DEFAULT_PREFERENCES.phoneTextSizeMax).toBe(
      "extra-extra-extra-large",
    );
    const prefs = await store.loadPreferences();
    expect(prefs.phoneTextSizeMax).toBe("extra-extra-extra-large");
    expect(prefs.phoneTextSizeMaxFault).toBeNull();
  });

  it("loads the stored size", async () => {
    const { store } = await phoneStore({
      "phone.text_size_max": "accessibility-large",
    });
    const prefs = await store.loadPreferences();
    expect(prefs.phoneTextSizeMax).toBe("accessibility-large");
  });

  it("a stored value that is no iOS size is reported, and the shipped size runs", async () => {
    const { store } = await phoneStore({ "phone.text_size_max": 53 });
    const prefs = await store.loadPreferences();
    expect(prefs.phoneTextSizeMax).toBe("extra-extra-extra-large");
    expect(prefs.phoneTextSizeMaxFault).toContain("phone.text_size_max is 53");
  });

  it("saves a size and every window hears it", async () => {
    const { store, written } = await phoneStore();
    const heard: [string, unknown][] = [];
    await store.onPreferencesChange((k, v) => heard.push([k, v]));
    await store.setPhoneTextSizeMax("accessibility-medium");
    expect(written()).toEqual([
      ["phone.text_size_max", "accessibility-medium"],
    ]);
    await vi.waitFor(() =>
      expect(heard).toEqual([["phoneTextSizeMax", "accessibility-medium"]]),
    );
  });

  it("refuses, and stores nothing, for a value that is no iOS size", async () => {
    const { store, written } = await phoneStore();
    await expect(store.setPhoneTextSizeMax("huge" as never)).rejects.toThrow(
      "phone.text_size_max",
    );
    expect(written()).toEqual([]);
  });
});
