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
  UnlockWithSetting: () => <div data-testid="unlock-with" />,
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

// The row writes the phone's own lock declaration; the desktop has no phone
// lock, and a row there would write a store no shell reads.
describe("the phone lock row", () => {
  it("is on the phone's General settings", () => {
    vi.stubEnv("MODE", "mobile");
    render(<GeneralSection />);
    expect(screen.getByText("Phone lock")).toBeTruthy();
    expect(screen.getByTestId("unlock-with")).toBeTruthy();
  });

  it("is not on the desktop's", () => {
    vi.stubEnv("MODE", "development");
    render(<GeneralSection />);
    expect(screen.queryByText("Phone lock")).toBeNull();
    expect(screen.queryByTestId("unlock-with")).toBeNull();
  });
});
