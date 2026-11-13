// @vitest-environment jsdom

/**
 * The phone's settings sheet as a person meets it. Native commands answer
 * through Tauri's own IPC mock; the sheet, the settings app and its store are
 * the real ones.
 */

import { useSettingsSheet } from "@/modules/settings/settingsSheet";
import { SettingsSheet } from "@/settings/SettingsSheet";
// The sheet loads the settings app lazily. Imported here, it is compiled when
// the file loads, never inside a case's find.
import "@/settings/SettingsApp";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

beforeEach(() => {
  mockWindows("main");
  mockIPC(
    (cmd) => {
      if (cmd === "hylla_app_store_entries") return [];
      return null;
    },
    { shouldMockEvents: true },
  );
});

afterEach(async () => {
  act(() => useSettingsSheet.getState().close());
  cleanup();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

/**
 * The settings app's first render takes about 0.6 s on a busy machine, near
 * the find's 1 s default; this is about five times that render.
 */
const FIRST_RENDER = { timeout: 3_000 };

describe("the settings sheet", () => {
  // A close floating over the header covers whichever tab scrolls under it;
  // in the header's own row it takes its room and the tabs get the rest.
  it("puts Close in the tab strip's row, never over it", async () => {
    render(<SettingsSheet />);
    act(() => useSettingsSheet.getState().show("shortcuts"));
    const tabs = await screen.findByRole("tablist", {}, FIRST_RENDER);
    const close = screen.getByRole("button", { name: "Close" });
    const header = tabs.closest("header");
    expect(header).not.toBe(null);
    expect(header?.contains(close)).toBe(true);
    expect(screen.getAllByRole("button", { name: "Close" })).toHaveLength(1);
  });

  // Sideways, the notch stands at one side of the screen: a sheet that drops
  // the side insets puts Close under it, where a tap reaches nothing.
  it("keeps every side of the sheet clear of the notch and the home bar", async () => {
    vi.stubEnv("MODE", "mobile");
    // jsdom has none; the phone's settings measure their rows with one.
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    render(<SettingsSheet />);
    act(() => useSettingsSheet.getState().show("shortcuts"));
    const close = await screen.findByRole(
      "button",
      { name: "Close" },
      FIRST_RENDER,
    );
    const sheet = close.closest('[data-side="bottom"]');
    expect(sheet).not.toBe(null);
    const classes = sheet?.className.split(/\s+/) ?? [];
    for (const side of ["t", "r", "b", "l"] as const) {
      const name = { t: "top", r: "right", b: "bottom", l: "left" }[side];
      expect(classes).toContain(
        `data-[side=bottom]:p${side}-[var(--safe-${name})]`,
      );
    }
    // A finger's target: 44 pt on the glass (`--touch-target`).
    expect(close.className.split(/\s+/)).toContain("size-(--touch-target)");
    // The insets are the page's own edge: in the sheet's popover colour they
    // read as a band laid over the page's last row.
    const page = sheet?.querySelector(".bg-background");
    expect({
      sheet: classes.filter((c) => /^bg-(?!clip)/.test(c)),
      page: page !== null && page !== undefined,
    }).toEqual({ sheet: ["bg-background"], page: true });
  });
});
