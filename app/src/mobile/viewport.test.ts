// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  requestReveal,
  trackVisualViewport as startTracking,
} from "./viewport";

/** Trackers still running, stopped after each test even when it fails. */
const running = new Set<() => void>();

function trackVisualViewport(root: HTMLElement): () => void {
  const stop = startTracking(root);
  const once = () => {
    running.delete(once);
    stop();
  };
  running.add(once);
  return once;
}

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
  // A failed test leaves its tracker listening, which would move the next
  // test's fields; stopping them all keeps one failure from hiding in many.
  for (const stop of [...running]) stop();
  document.body.replaceChildren();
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

  it("says how much of the layout viewport the keyboard covers", () => {
    const fake = install(874);
    const root = document.createElement("div");
    const stop = trackVisualViewport(root);
    expect(root.style.getPropertyValue("--vv-bottom")).toBe("0px");

    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    expect(root.style.getPropertyValue("--vv-bottom")).toBe("354px");
    stop();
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

/**
 * A pane that scrolls, holding a field at `fieldTop` inside 1000px of content.
 * jsdom lays nothing out, so the boxes are drawn here from the scroll offset.
 */
function pane(fieldTop: number, make: () => HTMLElement = () => textarea()) {
  const scroller = document.createElement("div");
  scroller.style.overflowY = "auto";
  let scrollTop = 0;
  Object.defineProperty(scroller, "scrollTop", {
    get: () => scrollTop,
    set: (v: number) => {
      scrollTop = Math.max(0, v);
    },
    configurable: true,
  });
  Object.defineProperty(scroller, "scrollHeight", { value: 1000 });
  Object.defineProperty(scroller, "clientHeight", { value: 874 });
  scroller.getBoundingClientRect = () => new DOMRect(0, 0, 390, 874);
  const field = make();
  field.getBoundingClientRect = () =>
    new DOMRect(0, fieldTop - scrollTop, 390, 40);
  scroller.append(field);
  document.body.append(scroller);
  return {
    scroller,
    field,
    remove: () => scroller.remove(),
  };
}

function textarea(): HTMLElement {
  return document.createElement("textarea");
}

describe("the focused field and the keyboard", () => {
  it("opening the keyboard brings the focused field above it", () => {
    const fake = install(874);
    const root = document.createElement("div");
    const stop = trackVisualViewport(root);
    const p = pane(700);
    p.field.focus();

    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    const box = p.field.getBoundingClientRect();
    expect(box.bottom).toBeLessThanOrEqual(520);
    expect(box.top).toBeGreaterThanOrEqual(0);
    stop();
    p.remove();
  });

  it("moving to another field while the keyboard is up brings that one too", () => {
    const fake = install(874);
    const root = document.createElement("div");
    const stop = trackVisualViewport(root);
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();
    const p = pane(640, () => document.createElement("input"));

    p.field.focus();
    runFrames();

    expect(p.field.getBoundingClientRect().bottom).toBeLessThanOrEqual(520);
    stop();
    p.remove();
  });

  it("a field already above the keyboard stays where it is", () => {
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    const p = pane(200);
    p.field.focus();

    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    expect(p.scroller.scrollTop).toBe(0);
    stop();
    p.remove();
  });

  it("the terminal's own input is left to the terminal", () => {
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    const p = pane(700, () => {
      const term = document.createElement("div");
      term.className = "xterm";
      term.append(document.createElement("textarea"));
      return term;
    });
    const input = p.field.querySelector("textarea") as HTMLTextAreaElement;
    // Its own box, below the keyboard: without one the reveal has nothing to
    // move, and this would pass with the terminal carve-out gone.
    input.getBoundingClientRect = () =>
      new DOMRect(0, 700 - p.scroller.scrollTop, 390, 40);
    input.focus();

    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    expect(p.scroller.scrollTop).toBe(0);
    stop();
    p.remove();
  });

  /**
   * A field typed into a form is typed to be sent. Bringing up the field and
   * leaving its Send under the keyboard leaves the answer unsendable until the
   * keyboard is put away.
   */
  function formPane(fieldTop: number, sendTop: number) {
    const p = pane(fieldTop, () => {
      const form = document.createElement("form");
      form.append(document.createElement("textarea"));
      const send = document.createElement("button");
      send.type = "submit";
      form.append(send);
      return form;
    });
    const at = (el: Element, top: number, height: number) => {
      el.getBoundingClientRect = () =>
        new DOMRect(0, top - p.scroller.scrollTop, 390, height);
    };
    const field = p.field.querySelector("textarea") as HTMLTextAreaElement;
    const send = p.field.querySelector("button") as HTMLButtonElement;
    at(field, fieldTop, 40);
    at(send, sendTop, 44);
    return { ...p, field, send };
  }

  it("brings a form's Send up with the field being typed into", () => {
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    const p = formPane(400, 560);
    p.field.focus();

    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    expect(p.send.getBoundingClientRect().bottom).toBeLessThanOrEqual(520);
    expect(p.field.getBoundingClientRect().top).toBeGreaterThanOrEqual(0);
    stop();
    p.remove();
  });

  it("keeps the field in view when its Send is too far below to fit with it", () => {
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    const p = formPane(400, 960);
    p.field.focus();

    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    const field = p.field.getBoundingClientRect();
    expect(field.top).toBeGreaterThanOrEqual(0);
    expect(field.bottom).toBeLessThanOrEqual(520);
    stop();
    p.remove();
  });

  /**
   * The answer box on a card unpins when the keyboard shortens its panel and
   * drops to its place below the question, with focus still in it. No focus
   * or keyboard event reports that move.
   */
  it("brings a field that moved under the keyboard back when asked", () => {
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    let top = 300;
    const p = pane(0);
    p.field.getBoundingClientRect = () =>
      new DOMRect(0, top - p.scroller.scrollTop, 390, 40);
    p.field.focus();
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();
    expect(p.scroller.scrollTop).toBe(0);

    top = 800;
    requestReveal();
    runFrames();

    const box = p.field.getBoundingClientRect();
    expect(box.bottom).toBeLessThanOrEqual(520);
    expect(box.top).toBeGreaterThanOrEqual(0);
    stop();
    p.remove();
  });

  it("asking with the keyboard down, or no tracker, moves nothing", () => {
    install(874);
    const p = pane(800);
    p.field.focus();
    requestReveal();
    expect(runFrames()).toBe(0);

    const stop = trackVisualViewport(document.createElement("div"));
    requestReveal();
    runFrames();
    expect(p.scroller.scrollTop).toBe(0);
    stop();
    p.remove();
  });

  /** Typing grows the box and wraps new lines onto its bottom edge. */
  it("an edit that takes the field under the keyboard brings it back", () => {
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    let height = 40;
    const p = pane(0);
    p.field.getBoundingClientRect = () =>
      new DOMRect(0, 420 - p.scroller.scrollTop, 390, height);
    p.field.focus();
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();
    expect(p.scroller.scrollTop).toBe(0);

    height = 160;
    p.field.dispatchEvent(new Event("input", { bubbles: true }));
    runFrames();

    expect(p.field.getBoundingClientRect().bottom).toBeLessThanOrEqual(520);
    stop();
    p.remove();
  });

  /**
   * A box taller than the space above the keyboard: its top in view would
   * leave the line being typed, at its end, under the keyboard.
   */
  it("keeps the line being typed in view in a field taller than the space", () => {
    const LINE = 20;
    // jsdom lays nothing out; a text box's own height here is its line count.
    Object.defineProperty(HTMLTextAreaElement.prototype, "scrollHeight", {
      configurable: true,
      get(this: HTMLTextAreaElement) {
        return this.value.split("\n").length * LINE;
      },
    });
    try {
      const fake = install(874);
      const stop = trackVisualViewport(document.createElement("div"));
      const p = pane(0);
      const field = p.field as HTMLTextAreaElement;
      field.style.lineHeight = `${LINE}px`;
      field.value = Array.from({ length: 30 }, (_, i) => `line ${i}`).join(
        "\n",
      );
      field.getBoundingClientRect = () =>
        new DOMRect(0, 100 - p.scroller.scrollTop, 390, 30 * LINE);
      field.focus();
      field.setSelectionRange(field.value.length, field.value.length);

      fake.vv.height = 520;
      fake.fire("resize");
      runFrames();
      runFrames();

      // The last line sits at 100 + 600 before any scroll.
      const caretBottom = 100 + 30 * LINE - p.scroller.scrollTop;
      expect(caretBottom).toBeLessThanOrEqual(520);
      expect(caretBottom).toBeGreaterThan(0);
      stop();
      p.remove();
    } finally {
      // The override is an own property; removing it restores jsdom's getter.
      Reflect.deleteProperty(HTMLTextAreaElement.prototype, "scrollHeight");
    }
  });

  it("stops following focus once released", () => {
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();
    stop();
    const p = pane(700, () => document.createElement("input"));

    p.field.focus();
    runFrames();

    expect(p.scroller.scrollTop).toBe(0);
    p.remove();
  });
});
