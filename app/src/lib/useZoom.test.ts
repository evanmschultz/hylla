// @vitest-environment jsdom

import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MOD_PROP } from "./platform";

// The zoom, the settings store and its writes, the shortcuts and Tauri's own
// webview API run for real. Only the desktop answers, through Tauri's own IPC
// mock: the webview's zoom command, and settings.db for the store.
const webview = { calls: [] as number[], fail: null as string | null };
/** Every zoom level the settings store wrote to settings.db, in order. */
let zoomWrites: unknown[];

function desktop(): void {
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      switch (cmd) {
        case "plugin:webview|set_webview_zoom":
          webview.calls.push(args.value as number);
          if (webview.fail) throw webview.fail;
          return null;
        case "hylla_app_store_set":
          if (args.key === "zoomLevel") zoomWrites.push(args.value);
          return null;
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
}

const cssZoom = () =>
  document.documentElement.style.getPropertyValue("--app-zoom");

beforeEach(() => {
  zoomWrites = [];
  webview.calls = [];
  webview.fail = null;
  document.documentElement.style.removeProperty("--app-zoom");
  desktop();
});
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

describe("applyWebviewZoom", () => {
  it("zooms the whole webview, not a CSS box", async () => {
    const { applyWebviewZoom } = await import("./useZoom");
    await applyWebviewZoom(1.5);
    expect(webview.calls).toEqual([1.5]);
    expect(cssZoom()).toBe("1.5");
  });

  it("clamps on the way out, so a stale value never reaches the webview", async () => {
    const { applyWebviewZoom } = await import("./useZoom");
    await applyWebviewZoom(3);
    await applyWebviewZoom(0.1);
    expect(webview.calls).toEqual([2, 0.5]);
  });

  // Each overlapping call waits its turn, so only the newest level is sent
  // after the one in flight, and a refused level that a newer one replaced
  // is never shown as the outcome.
  it("sends only the newest waiting level, and a refused one it replaced is not the outcome", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { applyWebviewZoom, useWebviewZoom } = await import("./useZoom");
    webview.fail = "not allowed";
    const first = applyWebviewZoom(1.2);
    webview.fail = null;
    const second = applyWebviewZoom(1.3);
    const third = applyWebviewZoom(1.4);
    await Promise.all([first, second, third]);
    expect(webview.calls).toEqual([1.2, 1.4]);
    expect(cssZoom()).toBe("1.4");
    expect(useWebviewZoom.getState()).toEqual({ applied: 1.4, error: null });
  });

  it("shows the refusal of the last level asked for, over an earlier success", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { applyWebviewZoom, useWebviewZoom } = await import("./useZoom");
    const settled = applyWebviewZoom(1.2);
    const last = applyWebviewZoom(1.7);
    // The first command is already in flight; refuse the one that follows it.
    webview.fail = "not allowed";
    await expect(Promise.all([settled, last])).rejects.toBe("not allowed");
    expect(webview.calls).toEqual([1.2, 1.7]);
    expect(useWebviewZoom.getState()).toEqual({
      applied: 1.2,
      error: "Could not zoom to 170%: not allowed",
    });
    expect(cssZoom()).toBe("1.2");
  });

  it("leaves a plain browser's own zoom alone", async () => {
    // A plain browser has no Tauri host at all.
    clearMocks();
    const { applyWebviewZoom } = await import("./useZoom");
    await applyWebviewZoom(1.5);
    expect(webview.calls).toEqual([]);
    expect(cssZoom()).toBe("");
  });

  // The window-button gap divides by the CSS value; it must never claim a
  // zoom the webview refused.
  it("fails loud and keeps the old value when the webview refuses", async () => {
    webview.fail = "not allowed";
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const { applyWebviewZoom } = await import("./useZoom");
    await expect(applyWebviewZoom(1.5)).rejects.toBe("not allowed");
    expect(cssZoom()).toBe("");
    expect(logged).toHaveBeenCalled();
  });

  it("records the refusal and the real zoom, and clears both on success", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { applyWebviewZoom, useWebviewZoom } = await import("./useZoom");
    await applyWebviewZoom(1.2);
    webview.fail = "not allowed";
    await expect(applyWebviewZoom(1.5)).rejects.toBe("not allowed");
    expect(useWebviewZoom.getState()).toEqual({
      applied: 1.2,
      error: "Could not zoom to 150%: not allowed",
    });
    webview.fail = null;
    await applyWebviewZoom(1.5);
    expect(useWebviewZoom.getState()).toEqual({ applied: 1.5, error: null });
  });
});

describe("useApplyZoom", () => {
  it("puts the stored level on the webview once prefs are loaded", async () => {
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const { useApplyZoom } = await import("./useZoom");
    usePreferencesStore.setState({ zoomLevel: 1.3, hydrated: false });
    const { rerender } = renderHook(() => useApplyZoom());
    expect(webview.calls).toEqual([]);
    act(() => usePreferencesStore.setState({ hydrated: true }));
    rerender();
    await waitFor(() => expect(webview.calls).toEqual([1.3]));
    act(() => usePreferencesStore.setState({ zoomLevel: 1.6 }));
    await waitFor(() => expect(webview.calls).toEqual([1.3, 1.6]));
  });

  // The main window has no zoom card; the toast is its only word of a refusal.
  it("says so in one toast when the webview refuses", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { toast } = await import("sonner");
    const shown = vi.spyOn(toast, "error").mockImplementation(() => 0);
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const { useApplyZoom } = await import("./useZoom");
    webview.fail = "not allowed";
    usePreferencesStore.setState({ zoomLevel: 1.9, hydrated: true });
    renderHook(() => useApplyZoom());
    await waitFor(() => expect(shown).toHaveBeenCalled());
    expect(shown).toHaveBeenCalledWith("Could not zoom to 190%: not allowed", {
      id: "zoom-error",
    });
  });

  it("does nothing when disabled, as an embedded sheet must", async () => {
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const { useApplyZoom } = await import("./useZoom");
    usePreferencesStore.setState({ zoomLevel: 1.3, hydrated: true });
    renderHook(() => useApplyZoom(false));
    await Promise.resolve();
    expect(webview.calls).toEqual([]);
  });
});

describe("useSecondaryWindowZoom", () => {
  const press = (key: string) => {
    const ev = new KeyboardEvent("keydown", {
      key,
      [MOD_PROP === "meta" ? "metaKey" : "ctrlKey"]: true,
      bubbles: true,
      cancelable: true,
    });
    window.dispatchEvent(ev);
    return ev.defaultPrevented;
  };

  it("answers the zoom keys the settings card advertises", async () => {
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const { useSecondaryWindowZoom } = await import("./useZoom");
    usePreferencesStore.setState({ zoomLevel: 1, hydrated: true });
    renderHook(() => useSecondaryWindowZoom(true));
    expect(press("=")).toBe(true);
    await waitFor(() => expect(zoomWrites).toEqual([1.1]));
  });

  it("leaves the keys to the host when embedded", async () => {
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const { useSecondaryWindowZoom } = await import("./useZoom");
    usePreferencesStore.setState({ zoomLevel: 1, hydrated: true });
    renderHook(() => useSecondaryWindowZoom(false));
    expect(press("=")).toBe(false);
    await new Promise((r) => setTimeout(r, 0));
    expect(zoomWrites).toEqual([]);
  });

  // A binding being recorded must receive the very keys a shortcut would take.
  it("stands aside while a new binding is being recorded", async () => {
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const { beginShortcutRecording } = await import(
      "@/modules/shortcuts/lib/recording"
    );
    const { useSecondaryWindowZoom } = await import("./useZoom");
    usePreferencesStore.setState({ zoomLevel: 1, hydrated: true });
    renderHook(() => useSecondaryWindowZoom(true));
    const end = beginShortcutRecording();
    expect(press("=")).toBe(false);
    end();
    expect(press("=")).toBe(true);
  });
});
