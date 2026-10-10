// @vitest-environment jsdom

import { clearDesktop } from "@/features/pairing/desktop.test-support";
import { act, cleanup, render, screen } from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import {
  type Answer,
  settingsHost,
} from "./sections/settingsHost.test-support";

/**
 * The settings window draws in its own page, and its first frame comes before
 * its settings have loaded. A row drawn then shows the defaults — the terminal
 * switch off, the font size 14 — as if they were the person's own, and a
 * person who changes one is changing a setting they cannot see.
 *
 * The window, every section and the settings store run for real; only the
 * desktop answers, through Tauri's own IPC mock.
 */

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});
beforeEach(() => {
  // The settings store reads once per page: each test is a fresh window.
  vi.resetModules();
});
afterEach(async () => {
  cleanup();
  await clearDesktop();
});

/** A fresh settings window whose saved settings come from `entries`. */
async function mount(entries: Answer) {
  const { desktop } = settingsHost({ hylla_app_store_entries: entries });
  const { ThemeProvider } = await import("@/modules/theme");
  const { SettingsApp } = await import("./SettingsApp");
  await act(async () => {
    render(
      <ThemeProvider>
        <SettingsApp initialTab="terminals" />
      </ThemeProvider>,
    );
  });
  return desktop;
}

const ownFont = () =>
  screen.queryByRole("switch", { name: "Own font for the terminal" });

// Each test loads the whole window and every section fresh: past the 5s
// default on a loaded machine, with no hang to hide.
describe("the settings window before its settings load", {
  timeout: 30_000,
}, () => {
  it("draws no setting until the saved ones are in", async () => {
    // The window and its theme each read them; both wait.
    const waiting: ((v: [string, unknown][]) => void)[] = [];
    const release = (v: [string, unknown][]) => {
      for (const r of waiting) r(v);
    };
    const desktop = await mount(
      () =>
        new Promise((r) => {
          waiting.push(r);
        }),
    );
    expect(ownFont()).toBeNull();
    expect(
      screen.getByRole("status", { name: "Settings" }).textContent,
    ).toMatch(/Loading/);
    await act(async () => {
      release([
        ["fontSettingsVersion", 1],
        ["terminalFontOverride", true],
      ]);
    });
    const own = await screen.findByRole("switch", {
      name: "Own font for the terminal",
    });
    expect(own.getAttribute("aria-checked")).toBe("true");
    expect(desktop.refused()).toEqual([]);
  });

  it("says so loudly when they cannot load, and draws no defaults in their place", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    await mount(() => {
      throw "settings.db is busy";
    });
    const alert = await screen.findByRole("alert");
    expect(ownFont()).toBeNull();
    expect(alert.textContent).toMatch(/could not load/i);
    expect(alert.textContent).toMatch(/settings\.db is busy/);
    // The theme's own read of the same settings fails too, and says so.
    expect(logged).toHaveBeenCalledWith(
      "The theme could not read the saved settings: settings.db is busy",
    );
    logged.mockRestore();
  });
});
