// @vitest-environment jsdom

import { describe, expect, it } from "vitest";
import { DEFAULT_PREFERENCES, setUpdatePref } from "./store";
import { answerIpc, writes } from "./store.test-support";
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

  // The real desktop store, over Tauri's IPC.
  it("store a declared value under its key", async () => {
    const calls = answerIpc({ desktop: {}, files: {} });
    await setUpdatePref("updateChannel", "beta");
    expect(
      calls
        .filter((c) => c.cmd === "hylla_app_store_set")
        .map((c) => c.args.store),
    ).toEqual(["settings"]);
    expect(writes(calls)).toEqual([["updates.channel", "beta"]]);
  });

  it("refuse an undeclared value loudly and store nothing", async () => {
    const calls = answerIpc({ desktop: {}, files: {} });
    const err = await setUpdatePref(
      "updateMode",
      "nightly" as unknown as "auto",
    ).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(UndeclaredUpdateValue);
    expect((err as Error).message).toBe(
      'updates.mode is "nightly". Use one of: auto, ask, manual, off.',
    );
    expect(writes(calls)).toEqual([]);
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
