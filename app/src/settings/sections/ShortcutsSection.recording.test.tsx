// @vitest-environment jsdom

import { MOD_PROP } from "@/lib/platform";
import { useSecondaryWindowZoom } from "@/lib/useZoom";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ShortcutsSection } from "./ShortcutsSection";
import { type Call, settingsHost } from "./settingsHost.test-support";

// The section, the window's zoom keys, the settings store and Tauri's own
// webview API run for real; only the native side answers, through Tauri's
// own IPC mock. Installed before any module loads: some ask the host as they
// import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});

function SettingsWindow() {
  useSecondaryWindowZoom(true);
  return <ShortcutsSection />;
}

let calls: Call[];

/** Every value the settings store wrote under `key`, oldest first. */
const writes = (key: string) =>
  calls
    .filter((c) => c.cmd === "hylla_app_store_set" && c.args.key === key)
    .map((c) => c.args.value);

beforeEach(() => {
  ({ calls } = settingsHost());
  // No user bindings: every shortcut runs on its defaults.
  usePreferencesStore.setState({
    zoomLevel: 1,
    hydrated: true,
    shortcuts: {} as ReturnType<
      typeof usePreferencesStore.getState
    >["shortcuts"],
  });
});
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("recording a shortcut in the settings window", () => {
  // The window's own zoom keys listen on the same keydown; they must not
  // swallow the very keys a user is assigning.
  it("gives the zoom keys to the recorder, not to zoom", async () => {
    render(<SettingsWindow />);
    fireEvent.click(
      screen.getByRole("button", { name: "Record shortcut for Zoom out" }),
    );
    fireEvent.keyDown(window, {
      key: "=",
      [MOD_PROP === "meta" ? "metaKey" : "ctrlKey"]: true,
    });
    await waitFor(() => expect(writes("shortcuts")).toHaveLength(1));
    expect(writes("zoomLevel")).toEqual([]);

    // Once recording ends the key zooms again.
    fireEvent.keyDown(window, {
      key: "=",
      [MOD_PROP === "meta" ? "metaKey" : "ctrlKey"]: true,
    });
    await waitFor(() => expect(writes("zoomLevel")).toEqual([1.1]));
  });
});
