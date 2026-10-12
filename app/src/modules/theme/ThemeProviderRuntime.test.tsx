// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, useTheme } from "./ThemeProvider";

// The real provider, settings store and surface layer run; only the desktop
// is a stand-in, through Tauri's own IPC mock, and only where a test sets it.

function ModeSwitch() {
  const { setMode } = useTheme();
  return (
    <button type="button" onClick={() => setMode("dark")}>
      dark
    </button>
  );
}

async function mountAndSettle() {
  render(
    <ThemeProvider>
      <button type="button">under the banner</button>
      <ModeSwitch />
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
const READ_FAULT = "The theme could not read the saved settings";

/** Rejections nobody handled while `run` and its follow-ups ran. */
async function unhandledDuring(run: () => Promise<void>): Promise<string[]> {
  const seen: string[] = [];
  const onRejection = (reason: unknown) => seen.push(String(reason));
  process.on("unhandledRejection", onRejection);
  try {
    await run();
    // A rejection is reported once the microtask queue drains.
    await new Promise((r) => setTimeout(r, 20));
  } finally {
    process.off("unhandledRejection", onRejection);
  }
  return seen;
}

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

/**
 * A plain browser page keeps no saved settings: the desktop store answers only
 * over IPC. Reading or writing it there fails every time, so the page logs an
 * error on every load and on every theme switch that no one can act on.
 */
describe("ThemeProvider saved settings by runtime", () => {
  it("outside Tauri: reads no saved settings and reports no read failure", async () => {
    await mountAndSettle();

    expect(reported.filter((r) => r.startsWith(READ_FAULT))).toEqual([]);
  });

  it("outside Tauri: switching the mode leaves no unhandled failure", async () => {
    await mountAndSettle();

    const seen = await unhandledDuring(async () => {
      await act(async () => {
        screen.getByRole("button", { name: "dark" }).click();
      });
    });

    expect(seen).toEqual([]);
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });

  it("inside Tauri: a failing settings read is still reported", async () => {
    mockIPC((cmd) => {
      throw new Error(`unanswered IPC command: ${cmd}`);
    });

    await mountAndSettle();

    expect(reported.some((r) => r.startsWith(READ_FAULT))).toBe(true);
  });
});
