// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const calls: { cmd: string; args: unknown }[] = [];

// jsdom has no ResizeObserver; WKWebView does, and the phone watches its
// iOS text size with one.
vi.hoisted(() => {
  (globalThis as Record<string, unknown>).ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async () => () => {},
}));
vi.mock("@/lib/hylla/transport", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/hylla/transport")>()),
  isTauriRuntime: () => true,
}));
vi.mock("@/modules/settings/settingsSheet", async (importOriginal) => ({
  ...(await importOriginal<
    typeof import("@/modules/settings/settingsSheet")
  >()),
  isPhoneBuild: () => true,
}));
vi.mock("@/lib/appStore", () => ({
  appStore: () => ({
    async set() {},
    async save() {},
    async has() {
      return false;
    },
    async delete() {
      return false;
    },
    async entries() {
      return [["zoomLevel", 1.5]];
    },
  }),
}));

const { MobileApp } = await import("./MobileApp");

beforeEach(() => {
  calls.length = 0;
  // mobile.html's own viewport, which the zoom rescales.
  document.head.innerHTML =
    '<meta name="viewport" content="width=device-width, initial-scale=1.0, viewport-fit=cover">';
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    switch (cmd) {
      // Never paired: the pairing screen is what shows.
      case "link_status":
        return null;
      case "plugin:store|load":
        return 1;
      case "plugin:store|has":
        return false;
      default:
        return null;
    }
  });
});
afterEach(() => {
  cleanup();
  clearMocks();
  document.head.innerHTML = "";
  document.documentElement.style.removeProperty("--app-zoom");
});

describe("the phone's screens before the app opens", () => {
  // Pairing, the lock and a broken link drew at 100% whatever the setting,
  // then the whole app jumped to it on unlock.
  it("draw at the stored zoom", async () => {
    render(<MobileApp />);
    await screen.findByRole("heading", { name: "Pair with your computer" });
    await waitFor(() =>
      expect(
        document.querySelector<HTMLMetaElement>('meta[name="viewport"]')
          ?.content,
      ).toBe("initial-scale=1.5, minimum-scale=1.5, viewport-fit=cover"),
    );
    // The page scales itself; nothing is asked of the shell.
    expect(calls.map((c) => c.cmd)).not.toContain("phone_set_zoom");
  });
});
