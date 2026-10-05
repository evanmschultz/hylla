// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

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
    async entries() {
      return [];
    },
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async () => () => {},
}));

// The jump is the subject: each section is a few real rows.
vi.mock("./sections/GeneralSection", async () => {
  const { SettingRow } = await import("./components/SettingRow");
  return {
    GeneralSection: () => (
      <div>
        <SettingRow title="Own font for the terminal">
          <button type="button" role="switch" aria-checked="false">
            Own font
          </button>
        </SettingRow>
        <SettingRow title="Code font weight">
          <button type="button">Normal</button>
        </SettingRow>
      </div>
    ),
  };
});
vi.mock("./sections/EditorSection", async () => {
  const { SettingRow } = await import("./components/SettingRow");
  return {
    EditorSection: () => (
      <SettingRow title="Vim mode">
        <button type="button" role="switch" aria-checked="false">
          Vim
        </button>
      </SettingRow>
    ),
  };
});
const blank = () => null;
vi.mock("./sections/AboutSection", () => ({ AboutSection: blank }));
vi.mock("./sections/AgentsSection", () => ({ AgentsSection: blank }));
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

beforeAll(() => {
  Element.prototype.scrollIntoView ??= () => {};
});
afterEach(cleanup);

async function search(text: string) {
  const box = screen.getByRole("searchbox", { name: "Search settings" });
  await act(async () => {
    fireEvent.change(box, { target: { value: text } });
  });
  return box;
}

async function pick(name: RegExp) {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
    await new Promise((r) => setTimeout(r, 20));
  });
}

const row = (title: string) =>
  document.querySelector(`[data-setting-title="${title}"]`);

describe("searching Settings", () => {
  it.each([
    ["window", false],
    ["phone sheet", true],
  ])("has a search box at the top (%s)", (_name, embedded) => {
    render(<SettingsApp embedded={embedded} />);
    const box = screen.getByRole("searchbox", { name: "Search settings" });
    const first = document.querySelector("main input, main button");
    expect(first).toBe(box);
  });

  it("jumps to a setting on another tab, marks it and puts focus on its control", async () => {
    render(<SettingsApp />);
    await search("vim");
    await pick(/Vim mode/);
    expect(
      screen.getByRole("tab", { name: /Editor/ }).getAttribute("aria-selected"),
    ).toBe("true");
    expect(row("Vim mode")?.hasAttribute("data-setting-found")).toBe(true);
    expect(row("Vim mode")?.contains(document.activeElement)).toBe(true);
  });

  it("finds by description words and moves the mark to the new row", async () => {
    render(<SettingsApp />);
    await search("vim");
    await pick(/Vim mode/);
    await search("thick code");
    await pick(/Code font weight/);
    expect(row("Code font weight")?.hasAttribute("data-setting-found")).toBe(
      true,
    );
    expect(document.querySelectorAll("[data-setting-found]")).toHaveLength(1);
  });

  it("a row behind a switch takes you to the switch and says so", async () => {
    render(<SettingsApp />);
    await search("terminal letter spacing");
    await pick(/Terminal letter spacing/);
    expect(
      row("Own font for the terminal")?.hasAttribute("data-setting-found"),
    ).toBe(true);
    expect(screen.getByRole("status").textContent).toMatch(
      /Terminal letter spacing shows when Own font for the terminal is on/,
    );
  });

  it("says when nothing matches", async () => {
    render(<SettingsApp />);
    await search("zebra");
    expect(screen.getByRole("status").textContent).toMatch(
      /No setting matches/,
    );
  });

  it("Enter takes the best match", async () => {
    render(<SettingsApp />);
    const box = await search("vim");
    await act(async () => {
      fireEvent.keyDown(box, { key: "Enter" });
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(row("Vim mode")?.hasAttribute("data-setting-found")).toBe(true);
  });
});
