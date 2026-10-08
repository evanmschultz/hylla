// @vitest-environment jsdom
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// A zoom attempt that throws before its first await (here: the webview handle
// itself cannot be built, because the host has not yet given the page its
// window metadata) must not leave the send loop claimed forever. The loop's
// `finally` clears its slot before the caller stores the loop's promise, so
// the stored promise is an already-settled one that nothing clears. Tauri's
// own webview API and IPC mock run here; only the desktop's answer is given.
const webview = { sent: [] as number[] };

beforeEach(() => {
  // The host answers commands, but has not yet said which window this is.
  mockIPC((cmd, raw) => {
    if (cmd === "plugin:webview|set_webview_zoom") {
      webview.sent.push((raw as { value: number }).value);
    }
    return null;
  });
});

afterEach(() => {
  clearMocks();
  document.documentElement.style.removeProperty("--app-zoom");
  vi.restoreAllMocks();
});

describe("a zoom that fails before it is sent", () => {
  it("does not stop every later zoom from being sent", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { applyWebviewZoom, useWebviewZoom } = await import("./useZoom");
    await expect(applyWebviewZoom(1.5)).rejects.toThrow(TypeError);
    expect(webview.sent).toEqual([]);

    // The handle works now: the next request must reach the webview.
    mockWindows("main");
    await expect(applyWebviewZoom(1.2)).resolves.toBeUndefined();
    expect(webview.sent).toEqual([1.2]);
    expect(useWebviewZoom.getState()).toEqual({ applied: 1.2, error: null });
  });
});
