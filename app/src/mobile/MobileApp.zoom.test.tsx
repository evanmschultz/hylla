// @vitest-environment jsdom

import { FakeNativeLink } from "@/lib/remote/nativeLinkFake.test-support";
import { clearMocks } from "@tauri-apps/api/mocks";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockPhoneShell, type ShellCall } from "./phoneShell.test-support";

let calls: ShellCall[] = [];

// The phone build: its settings live in the phone's own store files.
vi.stubEnv("MODE", "mobile");
// jsdom has no ResizeObserver; WKWebView does, and the phone watches its
// iOS text size with one.
vi.stubGlobal(
  "ResizeObserver",
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
  },
);

const { MobileApp } = await import("./MobileApp");

beforeEach(() => {
  // mobile.html's own viewport, which the zoom rescales.
  document.head.innerHTML =
    '<meta name="viewport" content="width=device-width, initial-scale=1.0, viewport-fit=cover">';
  // Never paired, so the pairing screen is what shows; the stored zoom is
  // the person's own setting, in the settings store's phone file.
  calls = mockPhoneShell({
    files: { "hylla-settings.json": { zoomLevel: 1.5 } },
    link: new FakeNativeLink(),
    events: true,
  });
});
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 20));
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
