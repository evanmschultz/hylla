// @vitest-environment jsdom

import { act, cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LOCAL_KEYS } from "@/lib/storageNames";
import { useMiniWindowGeometry } from "./useMiniWindowGeometry";

function Host() {
  const { ref } = useMiniWindowGeometry();
  return <div ref={ref} data-testid="mini" />;
}

beforeEach(() => {
  vi.stubGlobal("innerWidth", 1440);
  vi.stubGlobal("innerHeight", 900);
  const entries = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => entries.get(key) ?? null,
    setItem: (key: string, value: string) => entries.set(key, value),
    removeItem: (key: string) => entries.delete(key),
    clear: () => entries.clear(),
  });
});
afterEach(() => {
  cleanup();
  window.localStorage.clear();
  vi.unstubAllGlobals();
});

function geometry() {
  const { style } = render(<Host />).getByTestId("mini");
  return { x: style.left, y: style.top, w: style.width, h: style.height };
}

const defaults = { x: "924px", y: "284px", w: "500px", h: "600px" };

it("measures the available region, follows layout changes, and disconnects", () => {
  let notify: ResizeObserverCallback = () => {};
  const disconnect = vi.fn();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: ResizeObserverCallback) {
        notify = callback;
      }
      observe = vi.fn();
      disconnect = disconnect;
    },
  );
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    callback(0);
    return 0;
  });
  const region = document.createElement("div");
  region.dataset.aiMiniRegion = "";
  region.style.padding = "20px";
  let bottom = 828;
  vi.spyOn(region, "getBoundingClientRect").mockImplementation(
    () => ({ x: 20, y: 48, width: 1400, height: bottom - 48 }) as DOMRect,
  );
  document.body.append(region);
  const view = render(<Host />);
  const mini = view.getByTestId("mini");
  expect(mini.style.left).toBe("900px");
  expect(mini.style.top).toBe("208px");
  bottom = 780;
  act(() => notify([], {} as ResizeObserver));
  expect(mini.style.top).toBe("160px");
  view.unmount();
  expect(disconnect).toHaveBeenCalledOnce();
  window.localStorage.setItem(
    LOCAL_KEYS.miniWindowGeometry,
    JSON.stringify({ x: 37.5, y: 81, w: 612, h: 333 }),
  );
  const savedView = render(<Host />);
  expect(savedView.getByTestId("mini").style.left).toBe("37.5px");
  bottom = 720;
  act(() => notify([], {} as ResizeObserver));
  expect(savedView.getByTestId("mini").style.top).toBe("81px");
  savedView.unmount();
  region.remove();
});

describe("saved mini window geometry", () => {
  it.each([
    ["absent", null],
    ["invalid JSON", "{"],
    ["null", "null"],
    ["array", "[]"],
    ["missing field", '{"x":10,"y":20,"w":450}'],
    ["string size", '{"x":10,"y":20,"w":"450","h":300}'],
    ["infinite position", '{"x":1e400,"y":20,"w":450,"h":300}'],
    ["infinite size", '{"x":10,"y":20,"w":450,"h":1e400}'],
    ["negative size", '{"x":10,"y":20,"w":-450,"h":300}'],
    ["zero size", '{"x":10,"y":20,"w":450,"h":0}'],
  ])("uses the default for %s", (_name, raw) => {
    if (raw !== null)
      window.localStorage.setItem(LOCAL_KEYS.miniWindowGeometry, raw);
    expect(geometry()).toEqual(defaults);
  });

  it("preserves valid saved position and size, not the default offsets", () => {
    window.localStorage.setItem(
      LOCAL_KEYS.miniWindowGeometry,
      JSON.stringify({ x: 37.5, y: 81, w: 612, h: 333 }),
    );
    expect(geometry()).toEqual({
      x: "37.5px",
      y: "81px",
      w: "612px",
      h: "333px",
    });
  });

  it("reclamps saved geometry to a smaller viewport", () => {
    window.localStorage.setItem(
      LOCAL_KEYS.miniWindowGeometry,
      JSON.stringify({ x: 900, y: 500, w: 612, h: 333 }),
    );
    vi.stubGlobal("innerWidth", 320);
    vi.stubGlobal("innerHeight", 200);
    expect(geometry()).toEqual({ x: "0px", y: "0px", w: "320px", h: "200px" });
  });
});
