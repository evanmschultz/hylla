// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";

const KEY = "terminalComposeAutocorrect";

type Call = { cmd: string; args: Record<string, unknown> };

/**
 * The real settings store over Tauri's IPC boundary, on both of its paths:
 * the desktop's settings.db commands and the phone's store-plugin files. Only
 * the native side is answered here; every Hylla module in between is real.
 * `disk` keeps what each side has stored across a fresh module load, which is
 * how a relaunch reads a setting back.
 */
function answerIpc(disk: {
  desktop: Record<string, unknown>;
  files: Record<string, Record<string, unknown>>;
}): Call[] {
  const calls: Call[] = [];
  const paths = new Map<number, string>();
  const memory = new Map<number, Record<string, unknown>>();
  mockIPC((cmd, raw) => {
    const args = (raw ?? {}) as Record<string, unknown>;
    calls.push({ cmd, args });
    if (cmd.startsWith("plugin:event|")) return null;
    const key = args.key as string;
    switch (cmd) {
      case "hylla_app_store_entries":
        return Object.entries(disk.desktop);
      case "hylla_app_store_set":
        disk.desktop[key] = args.value;
        return null;
      case "plugin:store|load": {
        const rid = paths.size + 1;
        const path = args.path as string;
        paths.set(rid, path);
        memory.set(rid, structuredClone(disk.files[path] ?? {}));
        return rid;
      }
    }
    const rid = args.rid as number;
    const held = memory.get(rid);
    if (!held) throw new Error(`unanswered IPC command: ${cmd}`);
    switch (cmd) {
      case "plugin:store|entries":
        return Object.entries(held);
      case "plugin:store|set":
        held[key] = args.value;
        return null;
      case "plugin:store|clear":
        for (const k of Object.keys(held)) delete held[k];
        return null;
      case "plugin:store|save":
        disk.files[paths.get(rid) as string] = structuredClone(held);
        return null;
      default:
        throw new Error(`unanswered IPC command: ${cmd}`);
    }
  });
  return calls;
}

/** The store picks its path when its module loads, so each build loads fresh. */
async function freshStore(build: "desktop" | "mobile") {
  vi.resetModules();
  if (build === "mobile") vi.stubEnv("MODE", "mobile");
  return import("./store");
}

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
    const written = calls
      .filter(
        (c) => c.cmd === "hylla_app_store_set" || c.cmd === "plugin:store|set",
      )
      .map((c) => [c.args.key, c.args.value]);
    expect(written).toEqual([[KEY, false]]);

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
