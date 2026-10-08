// @vitest-environment jsdom

import { ThemeProvider } from "@/modules/theme";
import { act, cleanup, render, screen } from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { GeneralSection } from "./GeneralSection";
import { settingsHost } from "./settingsHost.test-support";

// The section, its rows, the phone lock row and the theme run for real; only
// the native side answers, through Tauri's own IPC mock. Installed before any
// module loads: some ask the host as they import.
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
  const host = settingsHost();
  await act(async () => {
    render(
      <ThemeProvider>
        <GeneralSection />
      </ThemeProvider>,
    );
  });
  return host;
}

// The row writes the phone's own lock declaration; the desktop has no phone
// lock, and a row there would write a store no shell reads.
describe("the phone lock row", () => {
  it("is on the phone's General settings, read from the phone's own store", async () => {
    vi.stubEnv("MODE", "mobile");
    const { calls } = await general();
    expect(screen.getByText("Phone lock")).toBeTruthy();
    expect(
      await screen.findByRole("radio", { name: "Face ID or passcode" }),
    ).toBeTruthy();
    expect(screen.getByRole("radio", { name: "Passcode only" })).toBeTruthy();
    expect(
      calls.some(
        (c) =>
          c.cmd === "plugin:store|load" && c.args.path === "hylla-mobile.json",
      ),
    ).toBe(true);
  });

  it("is not on the desktop's", async () => {
    vi.stubEnv("MODE", "development");
    await general();
    expect(screen.queryByText("Phone lock")).toBeNull();
    expect(
      screen.queryByRole("radio", { name: "Face ID or passcode" }),
    ).toBeNull();
  });
});

// Only the phone follows a system text size, so only the phone caps it.
describe("the largest text size row", () => {
  it("is on the phone's General settings, at the shipped size", async () => {
    vi.stubEnv("MODE", "mobile");
    await general();
    const row = screen.getByRole("combobox", { name: "Largest text size" });
    expect(row.textContent).toBe("XXXL");
  });

  it("is not on the desktop's", async () => {
    vi.stubEnv("MODE", "development");
    await general();
    expect(
      screen.queryByRole("combobox", { name: "Largest text size" }),
    ).toBeNull();
  });
});
