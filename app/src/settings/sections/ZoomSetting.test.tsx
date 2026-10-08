// @vitest-environment jsdom
import { applyWebviewZoom, useWebviewZoom } from "@/lib/useZoom";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Call, settingsHost } from "./settingsHost.test-support";
import { ZoomSetting } from "./ZoomSetting";

// The card, the zoom loop, the settings store and Tauri's own webview API run
// for real; only the native side answers, through Tauri's own IPC mock.
// Installed before any module loads: some ask the host as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
  // jsdom ships no ResizeObserver; the slider measures its thumb.
  (globalThis as Record<string, unknown>).ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

/** The webview's zoom command: what it was asked, and why it refuses. */
const webview = { fail: null as string | null, asked: [] as number[] };
let calls: Call[];

const zoomWrites = () =>
  calls
    .filter(
      (c) => c.cmd === "hylla_app_store_set" && c.args.key === "zoomLevel",
    )
    .map((c) => c.args.value);
const button = (name: string) =>
  screen.getByRole("button", { name }) as HTMLButtonElement;

beforeEach(() => {
  webview.fail = null;
  webview.asked = [];
  ({ calls } = settingsHost({
    "plugin:webview|set_webview_zoom": ({ value }) => {
      webview.asked.push(value as number);
      // A refused command crosses the IPC boundary as its words.
      if (webview.fail !== null) throw webview.fail;
      return null;
    },
  }));
  useWebviewZoom.setState({ applied: 1, error: null });
});
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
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
    webview.fail = "not allowed";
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
    webview.asked = [];
    await act(async () => {
      fireEvent.click(button("Try again"));
    });
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(webview.asked).toEqual([1.5]);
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
    // Long enough for a write the moves started to reach the host.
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
