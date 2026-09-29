// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));

/** The viewport the phone page ships with, read from the page itself. */
function shippedViewport(): string {
  const html = readFileSync(resolve(here, "../../mobile.html"), "utf8");
  const tag = html.match(/<meta\s+name="viewport"\s+content="([^"]*)"/);
  if (!tag) throw new Error("mobile.html has no viewport meta");
  return tag[1];
}

const phone = vi.hoisted(() => ({ invoked: [] as string[] }));
const toasts = vi.hoisted(() => ({ errors: [] as unknown[] }));

vi.mock("@/lib/hylla/transport", () => ({ isTauriRuntime: () => true }));
vi.mock("@/modules/settings/settingsSheet", () => ({
  isPhoneBuild: () => true,
}));
vi.mock("sonner", () => ({
  toast: { error: (m: unknown) => toasts.errors.push(m) },
}));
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
  emit: async () => {},
  listen: async () => () => {},
}));

function viewport(): HTMLMetaElement | null {
  return document.querySelector<HTMLMetaElement>('meta[name="viewport"]');
}

beforeEach(() => {
  phone.invoked = [];
  toasts.errors = [];
  document.head.innerHTML = `<meta name="viewport" content="${shippedViewport()}">`;
  document.documentElement.style.removeProperty("--app-zoom");
  vi.spyOn(console, "error").mockImplementation(() => {});
  (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ =
    {
      metadata: {
        currentWindow: { label: "main" },
        currentWebview: { label: "main" },
      },
      async invoke(cmd: string) {
        phone.invoked.push(cmd);
        // The phone's Tauri has no webview zoom command at all (Tauri
        // registers those on desktop only); any zoom sent there fails.
        if (cmd.includes("zoom")) throw `command ${cmd} not found`;
        return undefined;
      },
    };
});
afterEach(() => {
  cleanup();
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
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const { useApplyZoom, phoneViewport } = await import("./useZoom");
    usePreferencesStore.setState({ zoomLevel: 1, hydrated: true });
    renderHook(() => useApplyZoom());
    await waitFor(() => expect(viewport()?.content).toBe(phoneViewport(1)));
    await new Promise((r) => setTimeout(r, 20));
    expect(toasts.errors).toEqual([]);
  });
});
