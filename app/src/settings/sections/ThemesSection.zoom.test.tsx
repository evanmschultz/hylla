// @vitest-environment jsdom
import { ThemeProvider } from "@/modules/theme";
import { act, cleanup, render, screen } from "@testing-library/react";
import { emit } from "@tauri-apps/api/event";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  type Call,
  settingsHost,
  themeAuthority,
} from "./settingsHost.test-support";
import { ThemesSection } from "./ThemesSection";

// A native file drop arrives in window points; at 200% page zoom the point is
// twice the CSS px the drop zones are laid out in. The section, the theme and
// Tauri's own webview API run for real; only the native side answers,
// through Tauri's own IPC mock, and the drop arrives as the desktop sends it.
// Installed before any module loads: some ask the host as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});

// No OS plugin answers in jsdom, so the platform is not Windows: the drop
// point is in window points, as on macOS, not physical pixels.

const themes = themeAuthority();
let calls: Call[];

beforeEach(() => {
  ({ calls } = settingsHost({
    ...themes.answers,
    // Where the drop lands is decided before the file is read; the read
    // stops there.
    fs_stat: () => {
      throw "stop after the target is chosen";
    },
  }));
  document.documentElement.style.setProperty("--app-zoom", "2");
});
afterEach(async () => {
  cleanup();
  document.documentElement.style.removeProperty("--app-zoom");
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

/** A file dropped at window point (x, y), as the desktop sends it. */
async function dropAt(x: number, y: number) {
  await act(async () => {
    await emit("tauri://drag-drop", {
      paths: ["/tmp/mine.hylla-theme"],
      position: { x, y },
    });
    await new Promise((r) => setTimeout(r, 0));
  });
}

const stats = () => calls.filter((c) => c.cmd === "fs_stat");

describe("a file dropped on Themes at 200%", () => {
  beforeEach(async () => {
    await act(async () => {
      render(
        <ThemeProvider>
          <ThemesSection />
        </ThemeProvider>,
      );
    });
    const zone = screen.getByRole("button", {
      name: "Drop a .hylla-theme here or choose a file",
    });
    // Laid out at CSS px 100..200 on both axes.
    vi.spyOn(zone, "getBoundingClientRect").mockReturnValue({
      left: 100,
      right: 200,
      top: 100,
      bottom: 200,
      x: 100,
      y: 100,
      width: 100,
      height: 100,
      toJSON: () => ({}),
    });
  });

  it("lands on the zone under the cursor", async () => {
    // Window point (300, 300) is CSS px (150, 150): inside the zone.
    await dropAt(300, 300);
    expect(stats().map((c) => c.args.path)).toEqual(["/tmp/mine.hylla-theme"]);
  });

  it("does not land on a zone the cursor is not over", async () => {
    // Window point (150, 150) is CSS px (75, 75): outside it, though the raw
    // point is inside.
    await dropAt(150, 150);
    expect(stats()).toEqual([]);
  });
});
