// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));

/** The viewport the phone page ships with, read from the page itself. */
function shippedViewport(): string {
  const html = readFileSync(resolve(here, "../../mobile.html"), "utf8");
  const tag = html.match(/<meta\s+name="viewport"\s+content="([^"]*)"/);
  if (!tag) throw new Error("mobile.html has no viewport meta");
  return tag[1];
}

// The phone build, its zoom, the settings store and Tauri's own webview API
// run for real. Only the phone's native side answers, through Tauri's own IPC
// mock, and it has no webview zoom command at all (Tauri registers those on
// desktop only): any zoom sent there fails.
const phone = { invoked: [] as string[] };

function viewport(): HTMLMetaElement | null {
  return document.querySelector<HTMLMetaElement>('meta[name="viewport"]');
}

beforeEach(() => {
  phone.invoked = [];
  vi.stubEnv("MODE", "mobile");
  document.head.innerHTML = `<meta name="viewport" content="${shippedViewport()}">`;
  document.documentElement.style.removeProperty("--app-zoom");
  vi.spyOn(console, "error").mockImplementation(() => {});
  mockWindows("main");
  mockIPC(
    (cmd) => {
      phone.invoked.push(cmd);
      if (cmd.includes("zoom")) throw `command ${cmd} not found`;
      return null;
    },
    { shouldMockEvents: true },
  );
});
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
  document.head.innerHTML = "";
});

describe("zoom on the phone", () => {
  it("ships a viewport the zoom can rescale", () => {
    expect(shippedViewport()).toContain("viewport-fit=cover");
  });

  it("rescales the page's own viewport, asking the shell for nothing", async () => {
    const { applyWebviewZoom, useWebviewZoom, phoneViewport } = await import(
      "./useZoom"
    );
    await expect(applyWebviewZoom(1.5)).resolves.toBeUndefined();
    expect(useWebviewZoom.getState()).toEqual({ applied: 1.5, error: null });
    expect(viewport()?.content).toBe(phoneViewport(1.5));
    expect(phone.invoked).toEqual([]);
  });

  // No `width`: iOS then lays the page out 1/z as wide, so it reflows and
  // fills the screen instead of running off its right edge.
  it("lays the page out narrower by the zoom, never at device width", async () => {
    const { phoneViewport } = await import("./useZoom");
    const v = phoneViewport(1.5);
    expect(v).toContain("initial-scale=1.5");
    expect(v).toContain("minimum-scale=1.5");
    expect(v).not.toMatch(/\bwidth=/);
    // A notch-to-edge page stays one; losing this letterboxes the app.
    expect(v).toContain("viewport-fit=cover");
  });

  it("keeps the notch insets at their physical size under the zoom", () => {
    const css = readFileSync(
      resolve(here, "../styles/globals.css"),
      "utf8",
    ).replace(/\s+/g, " ");
    for (const side of ["top", "right", "bottom", "left"]) {
      expect(css).toContain(
        `--safe-${side}: calc(env(safe-area-inset-${side}) / var(--app-zoom));`,
      );
    }
  });

  it("fails loud when the page has no viewport to scale", async () => {
    document.head.innerHTML = "";
    const { applyWebviewZoom, useWebviewZoom } = await import("./useZoom");
    await expect(applyWebviewZoom(1.2)).rejects.toThrow(/no viewport/);
    expect(useWebviewZoom.getState().error).toMatch(/no viewport/);
  });

  it("opens at 100% without an error toast", async () => {
    const { toast } = await import("sonner");
    const shown = vi.spyOn(toast, "error");
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const { useApplyZoom, phoneViewport } = await import("./useZoom");
    usePreferencesStore.setState({ zoomLevel: 1, hydrated: true });
    renderHook(() => useApplyZoom());
    await waitFor(() => expect(viewport()?.content).toBe(phoneViewport(1)));
    await new Promise((r) => setTimeout(r, 20));
    expect(shown).not.toHaveBeenCalled();
    expect(phone.invoked.filter((c) => c.includes("zoom"))).toEqual([]);
  });
});
