// @vitest-environment jsdom

import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/**
 * The settings window draws in its own page, and its first frame comes before
 * its settings have loaded. A row drawn then shows the defaults — the terminal
 * switch off, the font size 14 — as if they were the person's own, and a
 * person who changes one is changing a setting they cannot see.
 */
const host = vi.hoisted(() => ({
  entries: (): Promise<[string, unknown][]> => Promise.resolve([]),
}));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ async setZoom() {} }),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({ listen: async () => () => {} }),
}));
vi.mock("@/lib/hylla/transport", () => ({ isTauriRuntime: () => true }));
vi.mock("@/lib/appStore", () => ({
  appStore: () => ({
    async set() {},
    async save() {},
    entries: () => host.entries(),
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async () => () => {},
}));
vi.mock("./sections/GeneralSection", async () => {
  const { usePreferencesStore } = await import(
    "@/modules/settings/preferences"
  );
  return {
    GeneralSection: () => {
      const on = usePreferencesStore((s) => s.terminalFontOverride);
      return (
        <div data-testid="general">
          Own font for the terminal: {on ? "on" : "off"}
        </div>
      );
    },
  };
});
const blank = () => null;
vi.mock("./sections/AboutSection", () => ({ AboutSection: blank }));
vi.mock("./sections/AgentsSection", () => ({ AgentsSection: blank }));
vi.mock("./sections/EditorSection", () => ({ EditorSection: blank }));
vi.mock("./sections/HarnessSection", () => ({ HarnessSection: blank }));
vi.mock("./sections/ModelsSection", () => ({ ModelsSection: blank }));
vi.mock("./sections/ShortcutsSection", () => ({ ShortcutsSection: blank }));
vi.mock("./sections/ThemesSection", () => ({ ThemesSection: blank }));
vi.mock("./sections/TrustedFoldersSection", () => ({
  TrustedFoldersSection: blank,
}));
vi.mock("./components/ShippedDefaultsNotice", () => ({
  ShippedDefaultsNotice: blank,
}));
vi.mock("@/features/pairing/PairingPanel", () => ({ PairingPanel: blank }));

beforeEach(() => {
  vi.resetModules();
});
afterEach(cleanup);

async function mount() {
  const { SettingsApp } = await import("./SettingsApp");
  await act(async () => {
    render(<SettingsApp />);
  });
}

describe("the settings window before its settings load", () => {
  it("draws no setting until the saved ones are in", async () => {
    let release: (v: [string, unknown][]) => void = () => {};
    host.entries = () =>
      new Promise((r) => {
        release = r;
      });
    await mount();
    expect(screen.queryByTestId("general")).toBeNull();
    expect(
      screen.getByRole("status", { name: "Settings" }).textContent,
    ).toMatch(/Loading/);
    await act(async () => {
      release([
        ["fontSettingsVersion", 1],
        ["terminalFontOverride", true],
      ]);
    });
    expect(screen.getByTestId("general").textContent).toMatch(/on$/);
  });

  it("says so loudly when they cannot load, and draws no defaults in their place", async () => {
    host.entries = () => Promise.reject(new Error("settings.db is busy"));
    await mount();
    expect(screen.queryByTestId("general")).toBeNull();
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toMatch(/could not load/i);
    expect(alert.textContent).toMatch(/settings\.db is busy/);
  });
});
