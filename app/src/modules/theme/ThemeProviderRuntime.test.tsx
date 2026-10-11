// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider } from "./ThemeProvider";

// The real provider, settings store and surface layer run; only the desktop
// is a stand-in, through Tauri's own IPC mock, and only where a test sets it.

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

let reported: string[] = [];

beforeEach(() => {
  reported = [];
  vi.spyOn(console, "error").mockImplementation((...parts: unknown[]) => {
    reported.push(parts.map(String).join(" "));
  });
});

afterEach(async () => {
  cleanup();
  // The provider lets go of its listeners as it unmounts.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

const LISTENER_FAULT = "The theme cannot hear settings changes";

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
    // No IPC carries a settings change here, so none is listened for.
    expect(reported.filter((r) => r.includes(LISTENER_FAULT))).toEqual([]);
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
    // The settings-change listener was refused too; that is said, not dropped.
    expect(reported).toContain(`${LISTENER_FAULT}: listener denied`);
  });
});
