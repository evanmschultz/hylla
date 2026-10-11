// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { answerIpc, freshStore, writes } from "./store.test-support";

const KEY = "terminalComposeAutocorrect";

afterEach(() => {
  clearMocks();
  vi.unstubAllEnvs();
  vi.resetModules();
});

// DL-453 item 4: broken if Compose ships with autocorrect or capitals off.
describe.each([
  "mobile",
  "desktop",
] as const)("Compose autocorrect setting, %s build", (build) => {
  it("is on for a person who never touched it", async () => {
    answerIpc({ desktop: {}, files: {} });
    const store = await freshStore(build);
    expect(store.DEFAULT_PREFERENCES.terminalComposeAutocorrect).toBe(true);
    const prefs = await store.loadPreferences();
    expect(prefs.terminalComposeAutocorrect).toBe(true);
  });

  it("stays off after a relaunch once turned off, and writes only its key", async () => {
    const disk = { desktop: {}, files: {} };
    const calls = answerIpc(disk);
    const first = await freshStore(build);
    await first.setTerminalComposeAutocorrect(false);
    expect(writes(calls)).toEqual([[KEY, false]]);

    const relaunched = await freshStore(build);
    const prefs = await relaunched.loadPreferences();
    expect(prefs.terminalComposeAutocorrect).toBe(false);
  });
});

it("keeps the phone's setting in the phone's own settings file", async () => {
  const disk = {
    desktop: {} as Record<string, unknown>,
    files: {} as Record<string, Record<string, unknown>>,
  };
  answerIpc(disk);
  const store = await freshStore("mobile");
  await store.setTerminalComposeAutocorrect(false);
  expect(disk.files["hylla-settings.json"]).toEqual({ [KEY]: false });
  expect(disk.desktop).toEqual({});
});
