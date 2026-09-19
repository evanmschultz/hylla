// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn(async () => undefined);
const toast = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("sonner", () => ({ toast }));

function viewport(compact: boolean): void {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: compact && query === "(max-width: 767px)",
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }));
}

async function load(mode: string) {
  vi.stubEnv("MODE", mode);
  vi.resetModules();
  const settings = await import("./openSettingsWindow");
  const sheet = await import("./settingsSheet");
  return { settings, sheet };
}

describe("openSettingsWindow", () => {
  beforeEach(() => {
    invoke.mockClear();
    toast.mockClear();
  });
  afterEach(() => {
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
  });

  it("the phone build opens the in-app settings sheet and never invokes open_settings_window", async () => {
    viewport(true);
    const { settings, sheet } = await load("mobile");
    expect(sheet.useSettingsSheet.getState().open).toBe(false);
    await settings.openSettingsWindow("shortcuts");
    expect(sheet.useSettingsSheet.getState()).toMatchObject({
      open: true,
      tab: "shortcuts",
    });
    expect(invoke).not.toHaveBeenCalled();
    expect(toast).not.toHaveBeenCalled();
  });

  it("the desktop build at phone width keeps the separate settings window", async () => {
    viewport(true);
    const { settings, sheet } = await load("development");
    await settings.openSettingsWindow("shortcuts");
    expect(invoke).toHaveBeenCalledWith("open_settings_window", {
      tab: "shortcuts",
    });
    expect(sheet.useSettingsSheet.getState().open).toBe(false);
  });

  it("desktop width keeps the separate settings window", async () => {
    viewport(false);
    const { settings, sheet } = await load("development");
    await settings.openSettingsWindow("editor");
    expect(invoke).toHaveBeenCalledWith("open_settings_window", {
      tab: "editor",
    });
    expect(sheet.useSettingsSheet.getState().open).toBe(false);
  });

  it("the phone build hides desktop-only tabs and lands a hidden tab on general", async () => {
    viewport(false);
    const { settings, sheet } = await load("mobile");
    await settings.openSettingsWindow("pairing");
    expect(invoke).not.toHaveBeenCalled();
    expect(sheet.useSettingsSheet.getState()).toMatchObject({
      open: true,
      tab: "general",
    });
    for (const hidden of ["pairing", "models", "agents"] as const) {
      expect(sheet.visibleSettingsTabs()).not.toContain(hidden);
    }
    expect(sheet.visibleSettingsTabs()).toContain("general");
  });
});
