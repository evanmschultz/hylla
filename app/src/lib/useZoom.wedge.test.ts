// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";

// A zoom attempt that throws before its first await (here: the webview handle
// itself cannot be built) must not leave the send loop claimed forever. The
// loop's `finally` clears its slot before the caller stores the loop's
// promise, so the stored promise is an already-settled one that nothing clears.
const webview = vi.hoisted(() => ({ throwOnce: true, sent: [] as number[] }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => {
    if (webview.throwOnce) {
      webview.throwOnce = false;
      throw new TypeError("no webview metadata yet");
    }
    return {
      async setZoom(z: number) {
        webview.sent.push(z);
      },
    };
  },
}));
vi.mock("@/lib/hylla/transport", () => ({ isTauriRuntime: () => true }));
vi.mock("@/modules/settings/settingsSheet", () => ({
  isPhoneBuild: () => false,
}));

afterEach(() => {
  document.documentElement.style.removeProperty("--app-zoom");
  vi.restoreAllMocks();
});

describe("a zoom that fails before it is sent", () => {
  it("does not stop every later zoom from being sent", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const { applyWebviewZoom, useWebviewZoom } = await import("./useZoom");
    await expect(applyWebviewZoom(1.5)).rejects.toThrow(/metadata/);

    // The handle works now: the next request must reach the webview.
    await expect(applyWebviewZoom(1.2)).resolves.toBeUndefined();
    expect(webview.sent).toEqual([1.2]);
    expect(useWebviewZoom.getState()).toEqual({ applied: 1.2, error: null });
  });
});
