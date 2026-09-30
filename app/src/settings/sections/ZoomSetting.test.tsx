// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// jsdom ships no ResizeObserver; the slider measures its thumb.
vi.hoisted(() => {
  (globalThis as Record<string, unknown>).ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});
const webview = vi.hoisted(() => ({
  fail: null as Error | null,
  calls: [] as number[],
}));
const emitted = vi.hoisted(() => ({ prefs: [] as unknown[] }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    async setZoom(z: number) {
      webview.calls.push(z);
      if (webview.fail) throw webview.fail;
    },
  }),
}));
vi.mock("@/lib/hylla/transport", () => ({ isTauriRuntime: () => true }));
vi.mock("@/modules/settings/settingsSheet", () => ({
  isPhoneBuild: () => false,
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
  emit: async (_event: string, payload: unknown) => {
    emitted.prefs.push(payload);
  },
  listen: async () => () => {},
}));

const { usePreferencesStore } = await import("@/modules/settings/preferences");
const { applyWebviewZoom, useWebviewZoom } = await import("@/lib/useZoom");
const { ZoomSetting } = await import("./ZoomSetting");

const zoomWrites = () =>
  (emitted.prefs as { key: string; value: unknown }[])
    .filter((p) => p.key === "zoomLevel")
    .map((p) => p.value);
const button = (name: string) =>
  screen.getByRole("button", { name }) as HTMLButtonElement;

beforeEach(() => {
  webview.fail = null;
  webview.calls = [];
  emitted.prefs = [];
  useWebviewZoom.setState({ applied: 1, error: null });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("the zoom card", () => {
  // A button that turns `disabled` under the keyboard drops focus to <body>.
  it("keeps focus on a button that reaches its limit", async () => {
    usePreferencesStore.setState({ zoomLevel: 1.9, hydrated: true });
    render(<ZoomSetting phone={false} />);
    const bigger = button("Bigger");
    bigger.focus();
    fireEvent.click(bigger);
    await waitFor(() => expect(zoomWrites()).toEqual([2]));
    act(() => usePreferencesStore.setState({ zoomLevel: 2 }));

    expect(bigger.disabled).toBe(false);
    expect(bigger.getAttribute("aria-disabled")).toBe("true");
    expect(document.activeElement).toBe(bigger);

    // At the limit it is inert, not merely styled.
    fireEvent.click(bigger);
    await Promise.resolve();
    expect(zoomWrites()).toEqual([2]);
  });

  it("never disables Reset or Smaller either", () => {
    usePreferencesStore.setState({ zoomLevel: 1, hydrated: true });
    render(<ZoomSetting phone={false} />);
    for (const name of ["Reset to 100%", "Smaller", "Bigger"]) {
      expect(button(name).disabled).toBe(false);
    }
    expect(button("Reset to 100%").getAttribute("aria-disabled")).toBe("true");
  });

  it("shows the real zoom and the error when the webview refuses", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    usePreferencesStore.setState({ zoomLevel: 1.5, hydrated: true });
    render(<ZoomSetting phone={false} />);
    webview.fail = new Error("not allowed");
    await act(async () => {
      await applyWebviewZoom(1.5).catch(() => undefined);
    });

    expect(screen.getByTestId("zoom-percent").textContent).toBe("100%");
    expect(
      screen
        .getByRole("slider", { name: "Zoom" })
        .getAttribute("aria-valuetext"),
    ).toBe("100%");
    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Could not zoom to 150%: not allowed");
    expect(alert.textContent).toContain("This window is at 100%.");

    // Try again asks the webview for the STORED zoom again; once it takes it
    // the alert goes.
    webview.fail = null;
    webview.calls = [];
    await act(async () => {
      fireEvent.click(button("Try again"));
    });
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(webview.calls).toEqual([1.5]);
    expect(useWebviewZoom.getState().applied).toBe(1.5);
    expect(screen.getByTestId("zoom-percent").textContent).toBe("150%");
  });

  // The settings window zooms itself, so a slider that zoomed on every move
  // rescaled under the pointer mid-drag: the thumb fell behind and the value
  // stepped backwards while the pointer moved on.
  it("zooms once, when the drag ends, and previews the level meanwhile", async () => {
    usePreferencesStore.setState({ zoomLevel: 1, hydrated: true });
    render(<ZoomSetting phone={false} />);
    const thumb = screen.getByRole("slider", { name: "Zoom" });
    const root = thumb.closest("[data-slot='slider']") as HTMLElement;
    // 0.5 .. 2.0 laid across 0 .. 150px: 1px is 1%.
    root.getBoundingClientRect = () =>
      ({
        left: 0,
        right: 150,
        width: 150,
        top: 0,
        bottom: 10,
        height: 10,
      }) as DOMRect;
    const captured = new Set<number>();
    root.setPointerCapture = (id: number) => void captured.add(id);
    root.hasPointerCapture = (id: number) => captured.has(id);
    root.releasePointerCapture = (id: number) => void captured.delete(id);

    const at = (clientX: number) => ({ pointerId: 1, button: 0, clientX });
    fireEvent.pointerDown(root, at(50));
    fireEvent.pointerMove(root, at(80));
    fireEvent.pointerMove(root, at(100));
    // Long enough for a write the moves started to reach the emitter.
    await act(() => new Promise((r) => setTimeout(r, 20)));

    expect(zoomWrites()).toEqual([]);
    expect(screen.getByTestId("zoom-percent").textContent).toBe("150%");
    expect(thumb.getAttribute("aria-valuetext")).toBe("150%");

    fireEvent.pointerUp(root, at(100));
    await waitFor(() => expect(zoomWrites()).toEqual([1.5]));
  });

  it("zooms on each arrow key, where no pointer is held", async () => {
    usePreferencesStore.setState({ zoomLevel: 1, hydrated: true });
    render(<ZoomSetting phone={false} />);
    const thumb = screen.getByRole("slider", { name: "Zoom" });
    fireEvent.keyDown(thumb, { key: "ArrowRight" });
    await waitFor(() => expect(zoomWrites()).toEqual([1.05]));
  });
});
