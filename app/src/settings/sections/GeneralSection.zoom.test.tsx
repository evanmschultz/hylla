// @vitest-environment jsdom

import { ThemeProvider } from "@/modules/theme";
import { act, cleanup, render, screen } from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { GeneralSection } from "./GeneralSection";
import { settingsHost } from "./settingsHost.test-support";

// The section, its rows and the theme run for real; only the native side
// answers, through Tauri's own IPC mock. Installed before any module loads:
// some ask the host as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});

beforeAll(() => {
  // jsdom has none; the zoom slider measures itself.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(async () => {
  cleanup();
  // Unmounting unlistens asynchronously; the mocks it calls must still exist.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.unstubAllEnvs();
});

async function general() {
  settingsHost();
  await act(async () => {
    render(
      <ThemeProvider>
        <GeneralSection />
      </ThemeProvider>,
    );
  });
}

const ZOOM_BUTTONS = ["Smaller", "Bigger", "Reset to 100%"];

// A finger needs a 44pt target; the desktop's pointer keeps the section's
// 32px row height. The card sizes itself by what General tells it it is on.
describe("the zoom card in General", () => {
  it("gives every zoom control a 44pt target on the phone", async () => {
    vi.stubEnv("MODE", "mobile");
    await general();
    for (const name of ZOOM_BUTTONS) {
      const button = screen.getByRole("button", { name });
      expect(button.getAttribute("data-size"), name).toBe("touch");
    }
    const slider = screen
      .getByRole("slider", { name: "Zoom" })
      .closest("[data-slot='slider']");
    expect(slider?.classList.contains("h-11")).toBe(true);
    expect(screen.getByText("Sizes the whole app.")).toBeTruthy();
  });

  it("keeps the desktop's row height, and names its keys, on the desktop", async () => {
    vi.stubEnv("MODE", "development");
    await general();
    for (const name of ZOOM_BUTTONS) {
      const button = screen.getByRole("button", { name });
      expect(button.classList.contains("h-8"), name).toBe(true);
      expect(button.getAttribute("data-size"), name).toBe("sm");
    }
    expect(screen.getByText("Sizes every window.")).toBeTruthy();
  });
});
