// @vitest-environment jsdom
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

// `set_webview_zoom` is an async Tauri command: each invoke runs as its own
// task, so two in flight at once can take effect in either order. The real
// app showed it: four zoom invokes sent together left the webview at the
// third value, not the last, in 1 run of 15. Here the desktop answers through
// Tauri's own IPC mock, and the newest command in flight always runs first,
// which is the order that loses. Everything above that answer is real.
const webview = {
  real: 1,
  pending: [] as { z: number; run: () => void }[],
};

beforeEach(() => {
  mockWindows("main");
  mockIPC((cmd, raw) => {
    if (cmd !== "plugin:webview|set_webview_zoom") return null;
    const z = (raw as { value: number }).value;
    return new Promise<null>((resolve) => {
      webview.pending.push({
        z,
        run: () => {
          webview.real = z;
          resolve(null);
        },
      });
    });
  });
});

afterEach(() => {
  clearMocks();
  document.documentElement.style.removeProperty("--app-zoom");
  webview.pending = [];
  webview.real = 1;
});

describe("zoom requests that overlap", () => {
  it("never claims a zoom the webview is not at", async () => {
    const { applyWebviewZoom, useWebviewZoom, appliedZoom } = await import(
      "./useZoom"
    );
    let settled = 0;
    const all = [applyWebviewZoom(1.5), applyWebviewZoom(1.2)].map((p) =>
      p.finally(() => {
        settled += 1;
      }),
    );
    for (let i = 0; i < 50 && settled < all.length; i++) {
      webview.pending.pop()?.run();
      await new Promise((r) => setTimeout(r, 0));
    }
    await Promise.all(all);

    // The drop maths and the window-button gap read this; the card shows it.
    expect(appliedZoom()).toBe(webview.real);
    expect(useWebviewZoom.getState().applied).toBe(webview.real);
    // The newest level asked for is where the webview ends.
    expect(webview.real).toBe(1.2);
  });
});
