import { describe, expect, it, vi } from "vitest";

const written = vi.hoisted(() => [] as [string, unknown][]);
const stores = vi.hoisted(() => [] as string[]);

vi.mock("@/lib/appStore", () => ({
  appStore: (id: string) => {
    stores.push(id);
    return {
      async set(k: string, v: unknown) {
        written.push([k, v]);
      },
      async save() {},
      async entries() {
        return [];
      },
    };
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async () => () => {},
}));
vi.mock("./settingsSheet", () => ({ isPhoneBuild: () => false }));

import { DEFAULT_PREFERENCES, setUpdatePref } from "./store";
import {
  mayApplyUpdate,
  readUpdatePrefs,
  UndeclaredUpdateValue,
  UPDATE_DEFAULTS,
  UPDATE_KEYS,
  withoutFault,
} from "./updates";

describe("update settings", () => {
  it("ship editable defaults inside the ordinary preferences", () => {
    expect(UPDATE_DEFAULTS).toEqual({
      updateMode: "ask",
      updateChannel: "stable",
      updateApply: "on_quit",
    });
    expect(DEFAULT_PREFERENCES).toMatchObject(UPDATE_DEFAULTS);
    expect(Object.values(UPDATE_KEYS)).toEqual([
      "updates.mode",
      "updates.channel",
      "updates.apply",
    ]);
  });

  it("store a declared value under its key", async () => {
    written.length = 0;
    await setUpdatePref("updateChannel", "beta");
    expect(stores).toEqual(["settings"]);
    expect(written).toEqual([["updates.channel", "beta"]]);
  });

  it("refuse an undeclared value loudly and store nothing", async () => {
    written.length = 0;
    const err = await setUpdatePref(
      "updateMode",
      "nightly" as unknown as "auto",
    ).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(UndeclaredUpdateValue);
    expect((err as Error).message).toBe(
      'updates.mode is "nightly". Use one of: auto, ask, manual, off.',
    );
    expect(written).toEqual([]);
  });

  it("read a stored undeclared value as a fault the user sees, never as that value", () => {
    const stored: Record<string, unknown> = {
      "updates.mode": "auto",
      "updates.apply": "sometime",
    };
    const { prefs, faults } = readUpdatePrefs((k) => stored[k]);
    expect(prefs).toEqual({
      updateMode: "auto",
      updateChannel: "stable",
      updateApply: "on_quit",
    });
    expect(faults).toEqual({
      updateApply:
        'updates.apply is "sometime". Use one of: now, on_quit, when_idle.',
    });
    expect(withoutFault(faults, "updateApply")).toEqual({});
    expect(withoutFault(faults, "updateMode")).toBe(faults);
  });

  it("apply now at once, on quit only at quit, when idle once no job runs", () => {
    const at = (idle: boolean, quitting: boolean) =>
      (["now", "on_quit", "when_idle"] as const).map((a) =>
        mayApplyUpdate(a, { idle, quitting }),
      );
    expect(at(false, false)).toEqual([true, false, false]);
    expect(at(true, false)).toEqual([true, false, true]);
    expect(at(false, true)).toEqual([true, true, true]);
  });
});
