// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => []),
}));
vi.mock("@tauri-apps/plugin-autostart", () => ({
  enable: vi.fn(async () => {}),
  disable: vi.fn(async () => {}),
  isEnabled: vi.fn(async () => false),
}));
vi.mock("@/modules/theme", () => ({
  useTheme: () => ({ mode: "system", setMode: () => {} }),
}));
vi.mock("./UpdatesSettings", () => ({ UpdatesSettings: () => null }));
vi.mock("./ReplayRingSetting", () => ({ ReplayRingSetting: () => null }));
vi.mock("@/mobile/UnlockWithSetting", () => ({
  UnlockWithSetting: () => null,
}));

import { GeneralSection } from "./GeneralSection";

beforeAll(() => {
  // jsdom has none; the zoom slider measures itself.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
});

const ZOOM_BUTTONS = ["Smaller", "Bigger", "Reset to 100%"];

// A finger needs a 44pt target; the desktop's pointer keeps the section's
// 32px row height. The card sizes itself by what General tells it it is on.
describe("the zoom card in General", () => {
  it("gives every zoom control a 44pt target on the phone", () => {
    vi.stubEnv("MODE", "mobile");
    render(<GeneralSection />);
    for (const name of ZOOM_BUTTONS) {
      const button = screen.getByRole("button", { name });
      expect(button.classList.contains("h-11"), name).toBe(true);
      expect(button.classList.contains("min-w-11"), name).toBe(true);
    }
    const slider = screen
      .getByRole("slider", { name: "Zoom" })
      .closest("[data-slot='slider']");
    expect(slider?.classList.contains("h-11")).toBe(true);
    expect(screen.getByText("Sizes the whole app.")).toBeTruthy();
  });

  it("keeps the desktop's row height, and names its keys, on the desktop", () => {
    vi.stubEnv("MODE", "development");
    render(<GeneralSection />);
    for (const name of ZOOM_BUTTONS) {
      const button = screen.getByRole("button", { name });
      expect(button.classList.contains("h-8"), name).toBe(true);
      expect(button.classList.contains("h-11"), name).toBe(false);
    }
    expect(screen.getByText("Sizes every window.")).toBeTruthy();
  });
});
