// @vitest-environment jsdom

import { MOD_PROP } from "@/lib/platform";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const emitted = vi.hoisted(() => ({ prefs: [] as unknown[] }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ async setZoom() {} }),
}));
vi.mock("@/lib/hylla/transport", () => ({ isTauriRuntime: () => true }));
vi.mock("@/lib/appStore", () => ({
  appStore: () => ({
    async set() {},
    async save() {},
    async entries() {
      return [];
    },
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async (_event: string, payload: unknown) => {
    emitted.prefs.push(payload);
  },
  listen: async () => () => {},
}));

const { usePreferencesStore } = await import("@/modules/settings/preferences");
const { useSecondaryWindowZoom } = await import("@/lib/useZoom");
const { ShortcutsSection } = await import("./ShortcutsSection");

function SettingsWindow() {
  useSecondaryWindowZoom(true);
  return <ShortcutsSection />;
}

const writes = (key: string) =>
  (emitted.prefs as { key: string; value: unknown }[])
    .filter((p) => p.key === key)
    .map((p) => p.value);

beforeEach(() => {
  emitted.prefs = [];
  // No user bindings: every shortcut runs on its defaults.
  usePreferencesStore.setState({
    zoomLevel: 1,
    hydrated: true,
    shortcuts: {} as ReturnType<
      typeof usePreferencesStore.getState
    >["shortcuts"],
  });
});
afterEach(cleanup);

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
