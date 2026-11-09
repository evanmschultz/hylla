// @vitest-environment jsdom

import { LOCAL_KEYS } from "@/lib/storageNames";
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useMiniWindowGeometry } from "./useMiniWindowGeometry";

function Host() {
  const { ref, onHeaderPointerDown, startResize } = useMiniWindowGeometry();
  return (
    <div ref={ref} data-testid="mini">
      <div data-testid="header" onPointerDown={onHeaderPointerDown} />
      <div data-testid="resize" onPointerDown={startResize("se")} />
    </div>
  );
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
  document.body.style.userSelect = "";
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function geometry() {
  const { style } = render(<Host />).getByTestId("mini");
  return { x: style.left, y: style.top, w: style.width, h: style.height };
}

function inlineGeometry(el: HTMLElement) {
  return {
    position: el.style.position,
    left: el.style.left,
    top: el.style.top,
    width: el.style.width,
    height: el.style.height,
    right: el.style.right,
    bottom: el.style.bottom,
  };
}

const cssOwnedGeometry = {
  position: "",
  left: "",
  top: "",
  width: "",
  height: "",
  right: "",
  bottom: "",
};

function pointer(
  target: HTMLElement,
  type: "pointerdown" | "pointermove" | "pointerup",
  x: number,
  y: number,
) {
  // MouseEvent supplies coordinates even when jsdom has no PointerEvent.
  const event = new MouseEvent(type, {
    bubbles: true,
    cancelable: true,
    button: 0,
    clientX: x,
    clientY: y,
  });
  Object.defineProperty(event, "pointerId", { value: 1 });
  fireEvent(target, event);
}

describe("CSS-owned default placement", () => {
  it("mounts without inline geometry or a storage write", () => {
    const save = vi.spyOn(window.localStorage, "setItem");
    const view = render(<Host />);
    expect(inlineGeometry(view.getByTestId("mini"))).toEqual(cssOwnedGeometry);
    expect(save).not.toHaveBeenCalled();
    view.unmount();
    expect(save).not.toHaveBeenCalled();
  });

  it("leaves a subthreshold header click in CSS placement without saving", () => {
    const save = vi.spyOn(window.localStorage, "setItem");
    const view = render(<Host />);
    const header = view.getByTestId("header");
    pointer(header, "pointerdown", 300, 150);
    pointer(header, "pointermove", 303, 152);
    pointer(header, "pointerup", 303, 152);
    expect(save).not.toHaveBeenCalled();
    expect(inlineGeometry(view.getByTestId("mini"))).toEqual(cssOwnedGeometry);
    view.unmount();
    const remount = render(<Host />);
    expect(inlineGeometry(remount.getByTestId("mini"))).toEqual(
      cssOwnedGeometry,
    );
    expect(save).not.toHaveBeenCalled();
  });

  it.each([
    ["header", { x: 270, y: 140, w: 460, h: 320 }],
    ["resize", { x: 240, y: 120, w: 490, h: 340 }],
  ] as const)("resolves the rendered rectangle for a %s gesture and restores it on remount", (handle, expected) => {
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
      callback(0);
      return 0;
    });
    const save = vi.spyOn(window.localStorage, "setItem");
    const view = render(<Host />);
    const mini = view.getByTestId("mini");
    // This is a gesture input, not evidence that CSS lays out this rectangle.
    const measure = vi
      .spyOn(mini, "getBoundingClientRect")
      .mockReturnValue(new DOMRect(240, 120, 460, 320));
    const target = view.getByTestId(handle);
    pointer(target, "pointerdown", 300, 150);
    expect(save).not.toHaveBeenCalled();
    pointer(target, "pointermove", 330, 170);
    expect(save).not.toHaveBeenCalled();
    pointer(target, "pointerup", 330, 170);
    expect(measure).toHaveBeenCalledOnce();
    expect(save).toHaveBeenCalledExactlyOnceWith(
      LOCAL_KEYS.miniWindowGeometry,
      expect.any(String),
    );
    const saved = window.localStorage.getItem(LOCAL_KEYS.miniWindowGeometry);
    expect(saved).not.toBeNull();
    if (saved === null) throw new Error("gesture geometry was not saved");
    expect(JSON.parse(saved)).toEqual(expected);
    const fixed = {
      position: "fixed",
      left: `${expected.x}px`,
      top: `${expected.y}px`,
      width: `${expected.w}px`,
      height: `${expected.h}px`,
      right: "",
      bottom: "",
    };
    expect(inlineGeometry(mini)).toEqual(fixed);
    view.unmount();
    save.mockClear();
    const remount = render(<Host />);
    expect(inlineGeometry(remount.getByTestId("mini"))).toEqual(fixed);
    expect(save).not.toHaveBeenCalled();
  });
});

it("leaves layout changes to CSS until geometry is user-owned", () => {
  const observe = vi.fn();
  vi.stubGlobal("ResizeObserver", observe);
  const save = vi.spyOn(window.localStorage, "setItem");
  const view = render(<Host />);
  const mini = view.getByTestId("mini");
  const measure = vi.spyOn(mini, "getBoundingClientRect");
  vi.stubGlobal("innerWidth", 320);
  vi.stubGlobal("innerHeight", 200);
  act(() => window.dispatchEvent(new Event("resize")));
  expect(inlineGeometry(mini)).toEqual(cssOwnedGeometry);
  expect(observe).not.toHaveBeenCalled();
  expect(measure).not.toHaveBeenCalled();
  expect(save).not.toHaveBeenCalled();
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
    const view = render(<Host />);
    expect(inlineGeometry(view.getByTestId("mini"))).toEqual(cssOwnedGeometry);
  });

  it("preserves valid saved position and size, not the default offsets", () => {
    window.localStorage.setItem(
      LOCAL_KEYS.miniWindowGeometry,
      JSON.stringify({ x: 37.5, y: 81, w: 612, h: 333 }),
    );
    const save = vi.spyOn(window.localStorage, "setItem");
    const view = render(<Host />);
    expect(inlineGeometry(view.getByTestId("mini"))).toEqual({
      position: "fixed",
      left: "37.5px",
      top: "81px",
      width: "612px",
      height: "333px",
      right: "",
      bottom: "",
    });
    expect(save).not.toHaveBeenCalled();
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
