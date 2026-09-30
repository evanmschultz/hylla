// @vitest-environment jsdom

import { MOD_PROP } from "@/lib/platform";
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const webview = vi.hoisted(() => ({ calls: [] as number[] }));
const emitted = vi.hoisted(() => ({ prefs: [] as unknown[] }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    async setZoom(z: number) {
      webview.calls.push(z);
    },
  }),
}));
vi.mock("@/lib/platform", async (original) => ({
  ...(await original<typeof import("@/lib/platform")>()),
  IS_MAC: true,
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({ listen: async () => () => {} }),
}));
vi.mock("@/lib/hylla/transport", () => ({ isTauriRuntime: () => true }));
vi.mock("@/lib/appStore", () => ({
  appStore: () => ({
    async set() {},
    async save() {},
    async entries() {
      return [["zoomLevel", 1.5]];
    },
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async (_event: string, payload: unknown) => {
    emitted.prefs.push(payload);
  },
  listen: async () => () => {},
}));
// The sections are not the subject; the window's own zoom wiring is.
const blank = () => null;
vi.mock("./sections/AboutSection", () => ({ AboutSection: blank }));
vi.mock("./sections/AgentsSection", () => ({ AgentsSection: blank }));
vi.mock("./sections/EditorSection", () => ({ EditorSection: blank }));
vi.mock("./sections/GeneralSection", () => ({ GeneralSection: blank }));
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

const { SettingsApp } = await import("./SettingsApp");

const zoomKey = () => {
  const ev = new KeyboardEvent("keydown", {
    key: "=",
    [MOD_PROP === "meta" ? "metaKey" : "ctrlKey"]: true,
    bubbles: true,
    cancelable: true,
  });
  window.dispatchEvent(ev);
  return ev.defaultPrevented;
};
const zoomWrites = () =>
  (emitted.prefs as { key: string; value: unknown }[])
    .filter((p) => p.key === "zoomLevel")
    .map((p) => p.value);

beforeEach(() => {
  webview.calls = [];
  emitted.prefs = [];
});
afterEach(cleanup);

describe("the settings window's zoom", () => {
  it("zooms its own webview to the stored level and answers the zoom keys", async () => {
    render(<SettingsApp initialTab="general" />);
    await waitFor(() => expect(webview.calls).toEqual([1.5]));
    expect(zoomKey()).toBe(true);
    await waitFor(() => expect(zoomWrites()).toEqual([1.6]));
  });

  // The OS draws the window buttons at a fixed size; a fixed CSS gap would
  // grow and shrink with the page zoom and slide under them.
  it("leaves the macOS window buttons a zoom-proof gap", () => {
    const { container } = render(<SettingsApp initialTab="general" />);
    const header = container.querySelector("header") as HTMLElement;
    expect(header.classList.contains("mac-window-buttons-gap-settings")).toBe(
      true,
    );
    expect(header.className).not.toMatch(/\bpl-\d/);
  });

  // The phone sheet shares the main webview, which already zooms and owns
  // the keys; a second owner would step twice per press.
  it("leaves both to the host when embedded", async () => {
    render(<SettingsApp embedded initialTab="general" />);
    await new Promise((r) => setTimeout(r, 20));
    expect(webview.calls).toEqual([]);
    expect(zoomKey()).toBe(false);
  });
});
