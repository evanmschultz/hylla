// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// The preferences leg is not the subject; it never answers, so the only IPC
// the provider can attempt is the theme authority feed.
vi.mock("@/modules/settings/store", () => ({
  DEFAULT_THEME_ID: "catppuccin",
  loadPreferences: vi.fn(() => new Promise(() => {})),
  onPreferencesChange: vi.fn(() => new Promise(() => {})),
  setTheme: vi.fn(),
  setThemeId: vi.fn(),
}));
vi.mock("./SurfaceLayer", () => ({ SurfaceLayer: () => null }));

import { ThemeProvider } from "./ThemeProvider";

async function mountAndSettle() {
  render(
    <ThemeProvider>
      <button type="button">under the banner</button>
    </ThemeProvider>,
  );
  // Let the feed's listener registration settle, whichever way it goes.
  await act(async () => {
    for (let i = 0; i < 5; i++) await Promise.resolve();
  });
}

afterEach(() => {
  cleanup();
  clearMocks();
});

/**
 * A plain browser page (the graph prototype, the devserver app) has no IPC to
 * carry a theme authority; asking for one raises a bridge error the user can do
 * nothing about, and the banner it raises covers the page header. Inside the
 * desktop shell the same failure is real and must stay loud.
 */
describe("ThemeProvider authority feed by runtime", () => {
  it("outside Tauri: starts no feed and shows no banner", async () => {
    expect(
      (globalThis as Record<string, unknown>).__TAURI_INTERNALS__,
    ).toBeUndefined();

    await mountAndSettle();

    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("inside Tauri: a failing feed still shows the banner", async () => {
    const calls: string[] = [];
    mockIPC((cmd) => {
      calls.push(cmd);
      if (cmd === "plugin:event|listen") throw new Error("listener denied");
      throw new Error(`unanswered IPC command: ${cmd}`);
    });

    await mountAndSettle();

    expect(calls).toContain("plugin:event|listen");
    expect(screen.getByRole("alert").textContent).toBe(
      "Theme authority unavailable: listener denied",
    );
  });
});
