// @vitest-environment jsdom

import {
  clearDesktop,
  type PairingDesktop,
} from "@/features/pairing/desktop.test-support";
import { setOsPlatform } from "@/modules/terminal/terminalBoundary.test-support";
import { act, cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { type Call, settingsHost } from "./sections/settingsHost.test-support";

// The window, every section, the settings store, the zoom loop and Tauri's
// own webview API run for real, on a Mac desktop whose saved zoom is 150%.
// The OS and the desktop answer before any module loads: the platform is
// read once, as the app reads it, and some modules ask the host as they
// import.
setOsPlatform("macos");
let desktop: PairingDesktop;
let calls: Call[];
const saved = () => ({ desktop: { zoomLevel: 1.5 }, files: {} });
({ desktop, calls } = settingsHost({}, saved()));
const { MOD_PROP } = await import("@/lib/platform");
const { ThemeProvider } = await import("@/modules/theme");
const { SettingsApp: Window } = await import("./SettingsApp");

function SettingsApp(props: { embedded?: boolean }) {
  return (
    <ThemeProvider>
      <Window initialTab="general" {...props} />
    </ThemeProvider>
  );
}

const zoomKey = () => {
  const ev = new KeyboardEvent("keydown", {
    key: "=",
    [MOD_PROP === "meta" ? "metaKey" : "ctrlKey"]: true,
    bubbles: true,
    cancelable: true,
  });
  window.dispatchEvent(ev);
  return ev.defaultPrevented;
};
/** Each zoom the webview was asked for, in order. */
const webviewZooms = () =>
  calls
    .filter((c) => c.cmd === "plugin:webview|set_webview_zoom")
    .map((c) => c.args.value);
/** Each zoom level the window saved, in order. */
const zoomWrites = () =>
  calls
    .filter(
      (c) => c.cmd === "hylla_app_store_set" && c.args.key === "zoomLevel",
    )
    .map((c) => c.args.value);

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});
beforeEach(() => {
  ({ desktop, calls } = settingsHost({}, saved()));
});
afterEach(async () => {
  cleanup();
  try {
    expect(desktop.refused()).toEqual([]);
  } finally {
    await clearDesktop();
  }
});

describe("the settings window's zoom", () => {
  it("zooms its own webview to the stored level and answers the zoom keys", async () => {
    render(<SettingsApp />);
    await waitFor(() => expect(webviewZooms()).toEqual([1.5]));
    expect(zoomKey()).toBe(true);
    await waitFor(() => expect(zoomWrites()).toEqual([1.6]));
  });

  // The OS draws the window buttons at a fixed size; a fixed CSS gap would
  // grow and shrink with the page zoom and slide under them.
  it("leaves the macOS window buttons a zoom-proof gap", async () => {
    const { container } = render(<SettingsApp />);
    await act(async () => {});
    const header = container.querySelector("header") as HTMLElement;
    expect(header.classList.contains("mac-window-buttons-gap-settings")).toBe(
      true,
    );
    expect(header.className).not.toMatch(/\bpl-\d/);
  });

  // The phone sheet shares the main webview, which already zooms and owns
  // the keys; a second owner would step twice per press.
  it("leaves both to the host when embedded", async () => {
    render(<SettingsApp embedded />);
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(webviewZooms()).toEqual([]);
    expect(zoomKey()).toBe(false);
  });
});
