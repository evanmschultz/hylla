// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { trackVisualViewport } from "./viewport";

type Listener = () => void;

function fakeViewport(height: number, offsetTop = 0) {
  const listeners = new Map<string, Set<Listener>>();
  const vv = {
    height,
    offsetTop,
    addEventListener(type: string, fn: Listener) {
      const set = listeners.get(type) ?? new Set<Listener>();
      set.add(fn);
      listeners.set(type, set);
    },
    removeEventListener(type: string, fn: Listener) {
      listeners.get(type)?.delete(fn);
    },
  };
  const fire = (type: string) => {
    for (const fn of listeners.get(type) ?? []) fn();
  };
  const count = (type: string) => listeners.get(type)?.size ?? 0;
  return { vv, fire, count };
}

function install(height: number) {
  const fake = fakeViewport(height);
  Object.defineProperty(window, "visualViewport", {
    value: fake.vv,
    configurable: true,
    writable: true,
  });
  Object.defineProperty(window, "innerHeight", {
    value: 874,
    configurable: true,
    writable: true,
  });
  return fake;
}

let frames: FrameRequestCallback[] = [];

function runFrames(): number {
  const queued = frames;
  frames = [];
  for (const fn of queued) fn(0);
  return queued.length;
}

vi.stubGlobal("requestAnimationFrame", (fn: FrameRequestCallback) => {
  frames.push(fn);
  return frames.length;
});
vi.stubGlobal("cancelAnimationFrame", () => {});

afterEach(() => {
  frames = [];
});

describe("trackVisualViewport", () => {
  it("writes the box once up front, before any event", () => {
    const { vv } = install(874);
    const root = document.createElement("div");
    const stop = trackVisualViewport(root);
    expect(root.dataset.keyboard).toBe("closed");
    expect(root.style.getPropertyValue("--vv-height")).toBe("874px");
    stop();
    expect(vv.height).toBe(874);
  });

  it("resize and scroll for one movement coalesce into a single write", () => {
    const fake = install(874);
    const root = document.createElement("div");
    const stop = trackVisualViewport(root);

    fake.vv.height = 520;
    fake.vv.offsetTop = 181;
    fake.fire("resize");
    fake.fire("scroll");
    // Neither event wrote on its own; a synchronous writer would already
    // have landed the open keyboard here, twice.
    expect(root.dataset.keyboard).toBe("closed");
    expect(runFrames()).toBe(1);
    expect(root.dataset.keyboard).toBe("open");
    expect(root.style.getPropertyValue("--vv-height")).toBe("520px");
    expect(root.style.getPropertyValue("--vv-top")).toBe("181px");
    stop();
  });

  it("an event that does not move the box writes nothing", () => {
    const fake = install(874);
    const root = document.createElement("div");
    const stop = trackVisualViewport(root);
    root.dataset.keyboard = "sentinel";

    fake.fire("scroll");
    runFrames();
    expect(root.dataset.keyboard).toBe("sentinel");
    stop();
  });

  it("a layout-viewport scroll is returned to the top", () => {
    install(874);
    const scrollTo = vi.fn();
    Object.defineProperty(window, "scrollTo", {
      value: scrollTo,
      configurable: true,
      writable: true,
    });
    const stop = trackVisualViewport(document.createElement("div"));
    Object.defineProperty(window, "scrollY", {
      value: 181,
      configurable: true,
      writable: true,
    });
    window.dispatchEvent(new Event("scroll"));
    expect(scrollTo).toHaveBeenCalledWith(0, 0);

    scrollTo.mockClear();
    stop();
    window.dispatchEvent(new Event("scroll"));
    expect(scrollTo).not.toHaveBeenCalled();
    Object.defineProperty(window, "scrollY", {
      value: 0,
      configurable: true,
      writable: true,
    });
  });

  it("unsubscribes both listeners", () => {
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    expect(fake.count("resize")).toBe(1);
    expect(fake.count("scroll")).toBe(1);
    stop();
    expect(fake.count("resize")).toBe(0);
    expect(fake.count("scroll")).toBe(0);
  });
});
