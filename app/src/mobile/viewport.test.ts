// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  revealField,
  setKeyboardBarHeight,
  trackVisualViewport,
} from "./viewport";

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

/** The layout viewport, as a page of this size reports it. */
function layout(width: number, height: number): void {
  for (const [name, value] of [
    ["innerWidth", width],
    ["innerHeight", height],
  ] as const) {
    Object.defineProperty(window, name, {
      value,
      configurable: true,
      writable: true,
    });
  }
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

  // A zoomed page counts the same keyboard in fewer px. An iPhone's landscape
  // keyboard at 155% is 106 of them, under what one is taken for unzoomed.
  it("knows a landscape keyboard on a zoomed page", () => {
    const fake = install(259);
    layout(564, 259);
    const page = document.documentElement;
    page.style.setProperty("--app-zoom", "1.55");
    const root = document.createElement("div");
    const stop = trackVisualViewport(root);
    try {
      fake.vv.height = 153;
      fake.fire("resize");
      runFrames();
      expect(root.dataset.keyboard).toBe("open");
    } finally {
      stop();
      page.style.removeProperty("--app-zoom");
    }
  });

  /**
   * Measured on an iPhone with a text box focused: WebKit shrank the layout
   * viewport itself, 874 to 566, the same as the visual one. Measured against
   * that the keyboard was nothing, so the tab bar stayed up over it and the
   * keyboard button offered to show a keyboard already showing.
   */
  it("knows a keyboard that shrinks the layout viewport with the visual one", () => {
    const fake = install(874);
    layout(402, 874);
    const root = document.createElement("div");
    const stop = trackVisualViewport(root);
    try {
      layout(402, 566);
      fake.vv.height = 566;
      fake.fire("resize");
      runFrames();
      expect(root.dataset.keyboard).toBe("open");
      // Overlays are told the same keyboard the shell is.
      expect(root.style.getPropertyValue("--vv-bottom")).toBe("308px");

      // Put away and raised again, it is a keyboard the second time too.
      layout(402, 874);
      fake.vv.height = 874;
      fake.fire("resize");
      runFrames();
      expect(root.dataset.keyboard).toBe("closed");
      layout(402, 566);
      fake.vv.height = 566;
      fake.fire("resize");
      runFrames();
      expect([
        root.dataset.keyboard,
        root.style.getPropertyValue("--vv-bottom"),
      ]).toEqual(["open", "308px"]);

      // A turned phone starts over: its full height is the new one.
      layout(874, 402);
      fake.vv.height = 402;
      fake.fire("resize");
      runFrames();
      expect(root.dataset.keyboard).toBe("closed");
    } finally {
      stop();
    }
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

  // To the screen, the bar on top of the keyboard is more keyboard.
  it("the keyboard bar is laid out as part of the keyboard, at once", () => {
    const fake = install(874);
    const root = document.createElement("div");
    const stop = trackVisualViewport(root);
    try {
      fake.vv.height = 520;
      fake.fire("resize");
      runFrames();
      setKeyboardBarHeight(52);
      // No frame waited for: the bar is drawn in the frame it appears.
      expect([
        root.style.getPropertyValue("--vv-height"),
        root.style.getPropertyValue("--vv-bottom"),
        root.dataset.keyboard,
      ]).toEqual(["468px", "406px", "open"]);
      setKeyboardBarHeight(0);
      expect(root.style.getPropertyValue("--vv-height")).toBe("520px");
    } finally {
      setKeyboardBarHeight(0);
      stop();
    }
  });

  it("a field is brought up above the keyboard bar, not under it", () => {
    const fake = install(874);
    const root = document.createElement("div");
    const stop = trackVisualViewport(root);
    const p = pane(480);
    try {
      setKeyboardBarHeight(52);
      p.field.focus();
      fake.vv.height = 520;
      fake.fire("resize");
      runFrames();
      runFrames();
      expect(p.field.getBoundingClientRect().bottom).toBeLessThanOrEqual(468);
    } finally {
      setKeyboardBarHeight(0);
      stop();
      p.remove();
    }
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
function pane(
  fieldTop: number,
  make: () => HTMLElement = () => textarea(),
  contentHeight = 1000,
  clientHeight = 874,
) {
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
  Object.defineProperty(scroller, "scrollHeight", { value: contentHeight });
  Object.defineProperty(scroller, "clientHeight", { value: clientHeight });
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

  // A file the "+" refused is said above the box. The box's pane scrolled
  // down to it, so a refusal drawn above the box landed out of sight.
  it("brings up what the form says above the field with it, where all of it fits", () => {
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    const p = pane(260, () => {
      const form = document.createElement("form");
      const said = document.createElement("div");
      said.setAttribute("data-shown-with-field", "");
      said.append(document.createElement("p"));
      form.append(said, document.createElement("textarea"));
      const send = document.createElement("button");
      send.type = "submit";
      form.append(send);
      return form;
    });
    const at = (el: Element, top: number, height: number) => {
      el.getBoundingClientRect = () =>
        new DOMRect(0, top - p.scroller.scrollTop, 390, height);
    };
    const said = p.field.querySelector(
      "[data-shown-with-field]",
    ) as HTMLElement;
    const field = p.field.querySelector("textarea") as HTMLTextAreaElement;
    const send = p.field.querySelector("button") as HTMLButtonElement;
    at(said, 150, 80);
    at(field, 260, 40);
    at(send, 310, 44);
    // Scrolled to the box: what is said above it is out of sight.
    p.scroller.scrollTop = 200;
    field.focus();

    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    expect(said.getBoundingClientRect().top).toBeGreaterThanOrEqual(0);
    expect(send.getBoundingClientRect().bottom).toBeLessThanOrEqual(520);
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
});

/** The height of one line of text in the boxes drawn below. */
const LINE = 24;

/**
 * jsdom lays out no text, so the caret's line is drawn here as a browser
 * would place it: each newline before the caret starts a line `LINE` tall.
 * The hidden copy the caret is read from ends in a marker span, and its
 * offset is what a real layout reports.
 */
function layOutCaretLines(): () => void {
  const proto = HTMLSpanElement.prototype;
  const top = Object.getOwnPropertyDescriptor(
    HTMLElement.prototype,
    "offsetTop",
  );
  const height = Object.getOwnPropertyDescriptor(
    HTMLElement.prototype,
    "offsetHeight",
  );
  Object.defineProperty(proto, "offsetTop", {
    configurable: true,
    get(this: HTMLElement) {
      const before = this.parentElement?.textContent ?? "";
      return (before.split("\n").length - 1) * LINE;
    },
  });
  Object.defineProperty(proto, "offsetHeight", {
    configurable: true,
    get: () => LINE,
  });
  return () => {
    delete (proto as unknown as Record<string, unknown>).offsetTop;
    delete (proto as unknown as Record<string, unknown>).offsetHeight;
    if (top) Object.defineProperty(HTMLElement.prototype, "offsetTop", top);
    if (height)
      Object.defineProperty(HTMLElement.prototype, "offsetHeight", height);
  };
}

/**
 * A text area at `fieldTop` in a scrolling pane that grows a line per line of
 * text, as the board's answer box does. `pinned` draws it where
 * `position: sticky` holds it: in place whatever the pane's scroll.
 */
function drawGrowingBox(fieldTop: number, pinned = false) {
  const p = pane(fieldTop);
  const box = p.field as HTMLTextAreaElement;
  box.getBoundingClientRect = () => {
    const lines = Math.max(4, box.value.split("\n").length);
    const top = pinned ? fieldTop : fieldTop - p.scroller.scrollTop;
    return new DOMRect(0, top, 390, lines * LINE);
  };
  return { ...p, box };
}

function type(box: HTMLTextAreaElement, text: string): void {
  box.value += text;
  box.setSelectionRange(box.value.length, box.value.length);
  box.dispatchEvent(new Event("input", { bubbles: true }));
}

/** Where the caret's line is on screen, drawn the way `layOutCaretLines` lays it. */
function caretLineBottom(box: HTMLTextAreaElement): number {
  const upTo = box.value.slice(0, box.selectionEnd);
  return box.getBoundingClientRect().top + upTo.split("\n").length * LINE;
}

describe("the line being typed and the keyboard", () => {
  // Released after every test, passing or not: a tracker left listening
  // scrolls the next test's pane and fails it for a reason not its own.
  let undo: (() => void)[] = [];
  let restore: () => void = () => {};
  afterEach(() => {
    for (const fn of undo.reverse()) fn();
    undo = [];
    restore();
    restore = () => {};
  });

  function keyboardUp() {
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    undo.push(stop);
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();
    return stop;
  }

  function growingBox(fieldTop: number, pinned = false) {
    const p = drawGrowingBox(fieldTop, pinned);
    undo.push(p.remove);
    return p;
  }

  it("typing line after line keeps the newest line above the keyboard", () => {
    restore = layOutCaretLines();
    const stop = keyboardUp();
    const p = growingBox(300);
    p.box.focus();
    runFrames();

    for (let i = 0; i < 12; i++) {
      type(p.box, `line ${i}\n`);
      runFrames();
      expect(caretLineBottom(p.box)).toBeLessThanOrEqual(520);
    }
    type(p.box, "the last line");
    runFrames();
    expect(caretLineBottom(p.box)).toBeLessThanOrEqual(520);
    // And the line before it, for context.
    expect(caretLineBottom(p.box) - 2 * LINE).toBeGreaterThanOrEqual(0);
    stop();
    p.remove();
  });

  it("a caret moved down a long answer brings its line up", () => {
    restore = layOutCaretLines();
    const stop = keyboardUp();
    const p = growingBox(100);
    // Taller than the space above the keyboard, so focus alone brings up
    // only the line the caret starts on, the first.
    p.box.value = Array.from({ length: 30 }, (_, i) => `line ${i}`).join("\n");
    p.box.setSelectionRange(0, 0);
    p.box.focus();
    runFrames();
    expect(p.scroller.scrollTop).toBe(0);

    p.box.setSelectionRange(p.box.value.length, p.box.value.length);
    document.dispatchEvent(new Event("selectionchange"));
    runFrames();

    expect(caretLineBottom(p.box)).toBeLessThanOrEqual(520);
    expect(caretLineBottom(p.box)).toBeGreaterThan(0);
    stop();
    p.remove();
  });

  it("a box taller than the space opens on the caret's line, not its top", () => {
    restore = layOutCaretLines();
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    undo.push(stop);
    const p = growingBox(100);
    p.box.value = Array.from({ length: 30 }, (_, i) => `line ${i}`).join("\n");
    p.box.setSelectionRange(p.box.value.length, p.box.value.length);
    p.box.focus();

    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    expect(caretLineBottom(p.box)).toBeLessThanOrEqual(520);
    expect(caretLineBottom(p.box)).toBeGreaterThan(0);
    stop();
    p.remove();
  });

  it("typing where the line already shows moves nothing", () => {
    restore = layOutCaretLines();
    const stop = keyboardUp();
    const p = growingBox(100);
    p.box.focus();
    runFrames();

    type(p.box, "a short answer");
    runFrames();

    expect(p.scroller.scrollTop).toBe(0);
    stop();
    p.remove();
  });

  it("a pinned box is never scrolled under: what the reader reads stays put", () => {
    restore = layOutCaretLines();
    const stop = keyboardUp();
    // Held at the keyboard's edge by `sticky`, so scrolling cannot move it.
    const p = growingBox(430, true);
    p.box.focus();
    runFrames();

    type(p.box, "one\ntwo\nthree\nfour\nfive");
    runFrames();

    expect(p.scroller.scrollTop).toBe(0);
    stop();
    p.remove();
  });

  it("a box that stops being pinned after the keyboard opens is brought back up", async () => {
    restore = layOutCaretLines();
    const fake = install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    undo.push(stop);
    // Pinned, the box sits at the pane's bottom edge whatever the scroll;
    // unpinned, it falls back to its place after a long question.
    const p = pane(700, () => {
      const form = document.createElement("form");
      form.className = "sticky";
      form.append(document.createElement("textarea"));
      return form;
    });
    undo.push(p.remove);
    const form = p.field as HTMLFormElement;
    const box = form.querySelector("textarea") as HTMLTextAreaElement;
    box.getBoundingClientRect = () =>
      form.className === "sticky"
        ? new DOMRect(0, 400, 390, 4 * LINE)
        : new DOMRect(0, 900 - p.scroller.scrollTop, 390, 4 * LINE);
    box.focus();

    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();
    expect(p.scroller.scrollTop).toBe(0);

    // The panel re-measured with the keyboard up and unpinned the box.
    form.className = "relative";
    await Promise.resolve();
    runFrames();

    expect(caretLineBottom(box)).toBeLessThanOrEqual(520);
    expect(box.getBoundingClientRect().top).toBeGreaterThanOrEqual(0);
  });

  /**
   * The board's answer box: it grows a line per line typed and pushes its
   * Send down under it. Revealing only the line being typed left Send behind
   * the keyboard's bar on the iPhone, unpressable until the keyboard went.
   */
  /** An answer box at `fieldTop` growing a line per line, its Send below it. */
  function answerForm(fieldTop: number) {
    const p = pane(fieldTop, () => {
      const form = document.createElement("form");
      form.append(document.createElement("textarea"));
      const send = document.createElement("button");
      send.type = "submit";
      form.append(send);
      return form;
    });
    undo.push(p.remove);
    const box = p.field.querySelector("textarea") as HTMLTextAreaElement;
    const send = p.field.querySelector("button") as HTMLButtonElement;
    const boxAt = () => {
      const lines = Math.max(4, box.value.split("\n").length);
      return new DOMRect(0, fieldTop - p.scroller.scrollTop, 390, lines * LINE);
    };
    box.getBoundingClientRect = boxAt;
    send.getBoundingClientRect = () =>
      new DOMRect(0, boxAt().bottom + 8, 120, 44);
    return { ...p, box, send };
  }

  it("typing line after line keeps the answer's Send above the keyboard too", () => {
    restore = layOutCaretLines();
    const stop = keyboardUp();
    const p = answerForm(200);
    p.box.focus();
    runFrames();

    for (let i = 0; i < 12; i++) {
      type(p.box, `line ${i}\n`);
      runFrames();
      expect(caretLineBottom(p.box), `line ${i}`).toBeLessThanOrEqual(520);
      const send = p.send.getBoundingClientRect();
      expect(send.bottom, `Send after line ${i}`).toBeLessThanOrEqual(520);
      expect(send.top, `Send after line ${i}`).toBeGreaterThanOrEqual(0);
    }
    stop();
  });

  // A zoomed phone leaves too little above the keyboard for the whole box
  // and its Send: the line being typed and Send come before the box's top.
  it("opening the keyboard over too little room brings the typed line and Send, not the box's top", () => {
    restore = layOutCaretLines();
    const fake = install(874);
    undo.push(trackVisualViewport(document.createElement("div")));
    // Box 300..396 (four lines), Send 404..448.
    const p = answerForm(300);
    p.box.value = "one\ntwo\nthree\nfour";
    p.box.setSelectionRange(p.box.value.length, p.box.value.length);
    p.box.focus();

    // 160px shows: 136 between the margins, less than the box and Send's 148.
    fake.vv.height = 160;
    fake.fire("resize");
    runFrames();
    runFrames();

    const send = p.send.getBoundingClientRect();
    expect(send.bottom).toBeLessThanOrEqual(160);
    expect(send.top).toBeGreaterThanOrEqual(0);
    expect(caretLineBottom(p.box)).toBeLessThanOrEqual(160);
    expect(caretLineBottom(p.box) - LINE).toBeGreaterThanOrEqual(0);
  });

  // The iPhone at 150%: the typed line and Send fit only edge to edge, with
  // none of the usual space kept at the keyboard. Send still comes up.
  it("brings the typed line and Send edge to edge when the kept space would not fit them", () => {
    restore = layOutCaretLines();
    const fake = install(874);
    undo.push(trackVisualViewport(document.createElement("div")));
    // An empty box at 300: its line 300..324, Send 404..448, 148 in all.
    const p = answerForm(300);
    p.box.focus();

    // 160px shows: 136 between the margins, 160 edge to edge.
    fake.vv.height = 160;
    fake.fire("resize");
    runFrames();
    runFrames();

    const send = p.send.getBoundingClientRect();
    expect(send.bottom).toBeLessThanOrEqual(160);
    expect(caretLineBottom(p.box) - LINE).toBeGreaterThanOrEqual(0);
  });

  // Typing there keeps them edge to edge: keeping the usual space for the
  // line alone would slide Send back under the keyboard on the first key.
  it("typing keeps the typed line and Send edge to edge", () => {
    restore = layOutCaretLines();
    const fake = install(874);
    undo.push(trackVisualViewport(document.createElement("div")));
    // Line and Send 148 in all; 150 shows, 126 of it between the margins,
    // so the line lands 2px from the top edge, inside the top margin.
    const p = answerForm(300);
    p.box.focus();
    fake.vv.height = 150;
    fake.fire("resize");
    runFrames();
    runFrames();
    expect(p.send.getBoundingClientRect().bottom).toBeLessThanOrEqual(150);

    type(p.box, "F");
    runFrames();

    const send = p.send.getBoundingClientRect();
    expect(send.bottom).toBeLessThanOrEqual(150);
    expect(send.top).toBeGreaterThanOrEqual(0);
    expect(caretLineBottom(p.box) - LINE).toBeGreaterThanOrEqual(0);
  });

  // Too little room for even the typed line and Send edge to edge: the
  // typed line wins, never the box's top, which is lines away from it.
  it("with room for neither the box nor Send, the typed line still shows", () => {
    restore = layOutCaretLines();
    const fake = install(874);
    undo.push(trackVisualViewport(document.createElement("div")));
    // Ten lines, 300..540, caret on the last; Send 548..592.
    const p = answerForm(300);
    p.box.value = Array.from({ length: 10 }, (_, i) => `line ${i}`).join("\n");
    p.box.setSelectionRange(p.box.value.length, p.box.value.length);
    p.box.focus();

    // 90px: the typed line and the one above it fit, not those and Send.
    fake.vv.height = 90;
    fake.fire("resize");
    runFrames();
    runFrames();

    expect(caretLineBottom(p.box)).toBeLessThanOrEqual(90);
    expect(caretLineBottom(p.box) - 2 * LINE).toBeGreaterThanOrEqual(0);

    type(p.box, " more");
    runFrames();
    expect(caretLineBottom(p.box)).toBeLessThanOrEqual(90);
    expect(caretLineBottom(p.box) - 2 * LINE).toBeGreaterThanOrEqual(0);
  });

  it("with the keyboard down, typing leaves a Send below the screen alone", () => {
    restore = layOutCaretLines();
    install(874);
    undo.push(trackVisualViewport(document.createElement("div")));
    // Box 780..876, Send 884..928: below the 874px screen, no keyboard up.
    const p = answerForm(780);
    p.box.focus();
    runFrames();

    type(p.box, "a line");
    runFrames();

    expect(p.scroller.scrollTop).toBe(0);
  });

  it("stops following typing once released", () => {
    restore = layOutCaretLines();
    const stop = keyboardUp();
    const p = growingBox(300);
    p.box.focus();
    runFrames();
    stop();

    for (let i = 0; i < 12; i++) type(p.box, `line ${i}\n`);
    runFrames();

    expect(p.scroller.scrollTop).toBe(0);
    p.remove();
  });
});

/**
 * A text box of fixed height, `rows` lines tall, whose text is longer than it
 * and so scrolls inside itself, as the board's answer box does once its
 * answer outgrows it. Its own scroll starts at the top, where a box left after
 * its width changed can hold it: turned sideways and back, its text wraps anew
 * and the scroll that showed the caret no longer does.
 */
function drawScrollingBox(
  fieldTop: number,
  rows: number,
  lines: number,
  contentHeight = 1000,
) {
  const p = pane(fieldTop, textarea, contentHeight);
  const box = p.field as HTMLTextAreaElement;
  let own = 0;
  Object.defineProperty(box, "scrollTop", {
    get: () => own,
    set: (v: number) => {
      own = Math.max(0, Math.min(v, lines * LINE - rows * LINE));
    },
    configurable: true,
  });
  Object.defineProperty(box, "scrollHeight", { get: () => lines * LINE });
  Object.defineProperty(box, "clientHeight", { get: () => rows * LINE });
  box.getBoundingClientRect = () =>
    new DOMRect(0, fieldTop - p.scroller.scrollTop, 390, rows * LINE);
  box.value = Array.from({ length: lines }, (_, i) => `line ${i}`).join("\n");
  box.setSelectionRange(box.value.length, box.value.length);
  return { ...p, box };
}

/**
 * The caret's line, and the line above it, in viewport px, read from the
 * box's own scroll as a browser draws it, with what of the box shows.
 */
function caretInBox(box: HTMLTextAreaElement) {
  const upTo = box.value.slice(0, box.selectionEnd);
  const lineTop = (upTo.split("\n").length - 1) * LINE;
  const rect = box.getBoundingClientRect();
  return {
    top: rect.top + lineTop - LINE - box.scrollTop,
    bottom: rect.top + lineTop + LINE - box.scrollTop,
    boxTop: rect.top,
    boxBottom: rect.top + box.clientHeight,
  };
}

function expectCaretShown(box: HTMLTextAreaElement, band: number): void {
  const at = caretInBox(box);
  // Inside the box's own visible part...
  expect(at.bottom).toBeLessThanOrEqual(at.boxBottom);
  expect(at.top).toBeGreaterThanOrEqual(at.boxTop);
  // ...and inside what the keyboard leaves of the screen.
  expect(at.bottom).toBeLessThanOrEqual(band);
  expect(at.top).toBeGreaterThanOrEqual(0);
}

describe("the caret inside a box that scrolls itself", () => {
  let undo: (() => void)[] = [];
  let restore: () => void = () => {};
  afterEach(() => {
    for (const fn of undo.reverse()) fn();
    undo = [];
    restore();
    restore = () => {};
  });

  function tracked() {
    const fake = install(874);
    undo.push(trackVisualViewport(document.createElement("div")));
    return fake;
  }

  function scrollingBox(
    fieldTop: number,
    rows: number,
    lines: number,
    contentHeight?: number,
  ) {
    const p = drawScrollingBox(fieldTop, rows, lines, contentHeight);
    undo.push(p.remove);
    return p;
  }

  it("the keyboard opening scrolls the box itself to the caret's line", () => {
    restore = layOutCaretLines();
    const fake = tracked();
    const p = scrollingBox(100, 4, 30);
    p.box.focus();
    runFrames();

    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    expectCaretShown(p.box, 520);
  });

  it("turning the phone with the keyboard up brings the caret's line back", () => {
    restore = layOutCaretLines();
    const fake = tracked();
    const p = scrollingBox(100, 4, 30);
    p.box.focus();
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    // Sideways: the text re-wraps and the box's own scroll is left behind.
    p.box.scrollTop = 0;
    fake.vv.height = 300;
    fake.fire("resize");
    window.dispatchEvent(new Event("orientationchange"));
    runFrames();
    runFrames();
    expectCaretShown(p.box, 300);

    // And back upright.
    p.box.scrollTop = 0;
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();
    expectCaretShown(p.box, 520);
  });

  it("a turn that leaves the visual viewport's box as it was still brings it back", () => {
    restore = layOutCaretLines();
    const fake = tracked();
    const p = scrollingBox(100, 4, 30);
    p.box.focus();
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    p.box.scrollTop = 0;
    window.dispatchEvent(new Event("resize"));
    runFrames();
    runFrames();
    expectCaretShown(p.box, 520);
  });

  it("the keyboard put away with the box still focused keeps the caret's line", () => {
    restore = layOutCaretLines();
    const fake = tracked();
    const p = scrollingBox(100, 4, 30);
    p.box.focus();
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    p.box.scrollTop = 0;
    fake.vv.height = 874;
    fake.fire("resize");
    runFrames();
    runFrames();
    expectCaretShown(p.box, 874);
  });

  it("focusing the box again, caret at the end, shows the caret's line", () => {
    restore = layOutCaretLines();
    const fake = tracked();
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    const p = scrollingBox(100, 4, 30);

    p.box.focus();
    runFrames();
    expectCaretShown(p.box, 520);
  });

  it("a caret already showing in the box moves nothing", () => {
    restore = layOutCaretLines();
    const fake = tracked();
    const p = scrollingBox(100, 4, 30);
    // The last four lines show: the caret's line and the one above it too.
    p.box.scrollTop = 26 * LINE;
    p.box.focus();
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    expect(p.box.scrollTop).toBe(26 * LINE);
    expect(p.scroller.scrollTop).toBe(0);
  });

  it("a box partly under the keyboard shows the caret's line in the part above it", () => {
    restore = layOutCaretLines();
    const fake = tracked();
    // Its pane cannot scroll: nothing but the box's own scroll can move it.
    // The caret sits mid-answer, as the box's own scroll cannot lift its
    // last line above the box's bottom edge.
    const p = scrollingBox(400, 8, 30, 874);
    const mid = p.box.value.indexOf("line 21");
    p.box.setSelectionRange(mid, mid);
    p.box.focus();

    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();

    const at = caretInBox(p.box);
    expect(at.bottom).toBeLessThanOrEqual(520);
    expect(at.top).toBeGreaterThanOrEqual(400);
  });

  it("stops following turns once released", () => {
    restore = layOutCaretLines();
    install(874);
    const stop = trackVisualViewport(document.createElement("div"));
    const p = scrollingBox(100, 4, 30);
    p.box.focus();
    runFrames();
    stop();

    p.box.scrollTop = 0;
    window.dispatchEvent(new Event("resize"));
    window.dispatchEvent(new Event("orientationchange"));
    runFrames();
    expect(p.box.scrollTop).toBe(0);
  });
});

describe("a box pinned under lines its pane holds over its top", () => {
  // Released after every test, passing or not: a tracker left listening
  // follows focus into the next test's pane.
  let undo: (() => void)[] = [];
  afterEach(() => {
    for (const fn of undo.reverse()) fn();
    undo = [];
  });

  function tracked() {
    const fake = install(874);
    undo.push(trackVisualViewport(document.createElement("div")));
    return fake;
  }

  /**
   * A board composer pinned under a card, a refusal showing and the keyboard
   * up, laid out by its own fit (`fitPinned`): the label line held over the
   * pane's top, 44 px, said by the box's scroll margin as the composer says
   * it; the refusal from 48, the box from 206, and Send's foot at 514, 6 px
   * above the 520 px the keyboard leaves. Every part is in sight.
   */
  function pinnedComposer() {
    const p = pane(206, () => {
      const form = document.createElement("form");
      const said = document.createElement("div");
      said.setAttribute("data-shown-with-field", "");
      said.append(document.createElement("p"));
      const box = document.createElement("textarea");
      box.style.scrollMarginTop = "44px";
      const send = document.createElement("button");
      send.type = "submit";
      form.append(said, box, send);
      return form;
    });
    const at = (el: Element, top: number, height: number) => {
      el.getBoundingClientRect = () =>
        new DOMRect(0, top - p.scroller.scrollTop, 390, height);
    };
    const said = p.field.querySelector(
      "[data-shown-with-field]",
    ) as HTMLElement;
    const field = p.field.querySelector("textarea") as HTMLTextAreaElement;
    const send = p.field.querySelector("button") as HTMLButtonElement;
    at(said, 48, 152);
    at(field, 206, 194);
    at(send, 470, 44);
    undo.push(p.remove);
    return { ...p, said, field, send };
  }

  it("typing in the box moves nothing: the refusal stays clear of the held lines", () => {
    const fake = tracked();
    const p = pinnedComposer();
    // The browser reads the margin the composer sets, as the pane's owner
    // means it.
    expect(getComputedStyle(p.field).scrollMarginTop).toBe("44px");
    p.field.focus();
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();
    expect(p.scroller.scrollTop).toBe(0);

    // A key typed mid-text. Kept a margin from the pane's foot, Send moved
    // up 6 px, and with it the refusal, under the held label line.
    p.field.dispatchEvent(new Event("input", { bubbles: true }));
    runFrames();
    expect(p.scroller.scrollTop).toBe(0);
    expect(p.said.getBoundingClientRect().top).toBeGreaterThanOrEqual(44);
    expect(p.send.getBoundingClientRect().bottom).toBeLessThanOrEqual(520);
  });

  it("a refusal under the held lines is brought out from under them, not just to the pane's top", () => {
    const fake = tracked();
    const p = pinnedComposer();
    // Scrolled 20 px: the refusal's top is at 28, under the 44 px held.
    p.scroller.scrollTop = 20;
    p.field.focus();
    fake.vv.height = 520;
    fake.fire("resize");
    runFrames();
    runFrames();
    expect(p.said.getBoundingClientRect().top).toBeGreaterThanOrEqual(44);
    expect(p.send.getBoundingClientRect().bottom).toBeLessThanOrEqual(520);
  });
});

describe("revealing a composer in a scrolled dock", () => {
  function composer(withMention: boolean) {
    const p = pane(
      144,
      () => {
        const form = document.createElement("form");
        form.setAttribute("data-composer", "");
        form.append(document.createElement("textarea"));
        const send = document.createElement("button");
        send.type = "submit";
        send.textContent = "Send";
        form.append(send);
        return form;
      },
      1000,
      322,
    );
    p.scroller.setAttribute("data-card-dock", "");
    p.scroller.getBoundingClientRect = () => new DOMRect(0, 45, 390, 322);
    p.scroller.scrollTop = 113;
    const field = p.field.querySelector("textarea") as HTMLTextAreaElement;
    const send = p.field.querySelector("button") as HTMLButtonElement;
    // jsdom has no layout: content moves by the dock's actual scroll delta.
    const at = (el: HTMLElement, top: number, height: number) => {
      el.getBoundingClientRect = () =>
        new DOMRect(0, top + 113 - p.scroller.scrollTop, 390, height);
    };
    at(field, 31, 44);
    at(send, withMention ? 380 : 90, 44);
    const picker = document.createElement("section");
    picker.setAttribute("data-mention-picker", "");
    const list = document.createElement("div");
    list.id = "dock-mention-list";
    list.setAttribute("role", "listbox");
    const selected = document.createElement("div");
    selected.id = "dock-mention-selected";
    selected.setAttribute("role", "option");
    selected.setAttribute("aria-selected", "true");
    selected.textContent = "orch";
    list.append(selected);
    picker.append(list);
    if (withMention) {
      field.value = "@";
      field.setAttribute("aria-controls", list.id);
      field.setAttribute("aria-activedescendant", selected.id);
      send.before(picker);
    }
    at(picker, 77, 290);
    at(selected, 330, 36);
    return { ...p, field, send, picker, selected };
  }

  it("still reveals an ordinary textarea and Send inside the dock", () => {
    const p = composer(false);
    try {
      revealField(p.field, { top: 0, bottom: 367 });

      const dock = p.scroller.getBoundingClientRect();
      expect(p.scroller.scrollTop).toBe(87);
      expect(p.field.getBoundingClientRect().top).toBeGreaterThanOrEqual(
        dock.top,
      );
      expect(p.send.getBoundingClientRect().bottom).toBeLessThanOrEqual(
        Math.min(dock.bottom, 367),
      );
    } finally {
      p.remove();
    }
  });

  it.each([
    "hidden",
    "unrelated",
  ])("still reveals the field when its picker is %s", (state) => {
    const p = composer(true);
    if (state === "hidden") p.picker.hidden = true;
    else p.field.setAttribute("aria-controls", "another-list");
    try {
      revealField(p.field, { top: 0, bottom: 367 });
      expect(p.scroller.scrollTop).toBe(87);
      expect(p.field.getBoundingClientRect().top).toBeGreaterThanOrEqual(
        p.scroller.getBoundingClientRect().top,
      );
    } finally {
      p.remove();
    }
  });

  it.each([
    "unrelated-first",
    "unrelated-last",
  ])("reveals the choice when one of several controlled IDs owns it: %s", (order) => {
    const p = composer(true);
    const unrelated = document.createElement("div");
    unrelated.id = "dock-unrelated-list";
    p.scroller.append(unrelated);
    const listId = p.field.getAttribute("aria-controls");
    p.field.setAttribute(
      "aria-controls",
      order === "unrelated-first"
        ? `${unrelated.id} ${listId}`
        : `${listId} ${unrelated.id}`,
    );
    try {
      revealField(p.field, { top: 0, bottom: 367 });

      expect(p.scroller.scrollTop).toBe(113);
      expect(p.selected.getBoundingClientRect().top).toBe(330);
      expect(p.selected.getBoundingClientRect().bottom).toBe(366);
      expect(p.field.getBoundingClientRect().top).toBe(31);
    } finally {
      p.remove();
    }
  });

  it.each([
    "Stryker",
    "was",
    "here!",
  ])("reveals the field when aria-controls is absent despite list ID %s", (id) => {
    const p = composer(true);
    const list = p.selected.parentElement!;
    list.id = id;
    p.field.removeAttribute("aria-controls");
    try {
      revealField(p.field, { top: 0, bottom: 367 });

      expect(p.scroller.scrollTop).toBe(87);
      expect(p.field.getBoundingClientRect().top).toBe(57);
      expect(p.selected.getBoundingClientRect().bottom).toBe(392);
    } finally {
      p.remove();
    }
  });

  it.each([
    "wrong-role",
    "missing-picker-marker",
  ])("reveals the field rather than a controlled active row with %s", (state) => {
    const p = composer(true);
    if (state === "wrong-role") p.selected.setAttribute("role", "button");
    else p.picker.removeAttribute("data-mention-picker");
    try {
      revealField(p.field, { top: 0, bottom: 367 });

      expect(p.scroller.scrollTop).toBe(87);
      expect(p.field.getBoundingClientRect().top).toBe(57);
      expect(p.selected.getBoundingClientRect().bottom).toBe(392);
    } finally {
      p.remove();
    }
  });

  it.each([
    330, 400,
  ])("reveals the field rather than a zero-height choice at %s", (top) => {
    const p = composer(true);
    p.selected.getBoundingClientRect = () =>
      new DOMRect(0, top + 113 - p.scroller.scrollTop, 390, 0);
    try {
      revealField(p.field, { top: 0, bottom: 367 });

      expect(p.scroller.scrollTop).toBe(87);
      expect(p.field.getBoundingClientRect().top).toBe(57);
      expect(p.selected.getBoundingClientRect().top).toBe(top + 26);
      expect(p.selected.getBoundingClientRect().height).toBe(0);
    } finally {
      p.remove();
    }
  });

  it("reveals the field in its pane when its valid controlled choice is outside that pane", () => {
    const p = composer(true);
    document.body.append(p.picker);
    p.picker.getBoundingClientRect = () => new DOMRect(0, 77, 390, 290);
    p.selected.getBoundingClientRect = () => new DOMRect(0, 330, 390, 36);
    try {
      expect(p.scroller.contains(p.field)).toBe(true);
      expect(p.scroller.contains(p.selected)).toBe(false);

      revealField(p.field, { top: 0, bottom: 367 });

      expect(p.scroller.scrollTop).toBe(87);
      expect(p.field.getBoundingClientRect().top).toBe(57);
      expect(p.selected.getBoundingClientRect().top).toBe(330);
      expect(p.selected.getBoundingClientRect().bottom).toBe(366);
    } finally {
      p.picker.remove();
      p.remove();
    }
  });

  it.each([
    89, 450,
  ])("brings an obscured picker choice back from scrollTop %s", (scrollTop) => {
    const p = composer(true);
    p.scroller.scrollTop = scrollTop;
    try {
      const before = p.selected.getBoundingClientRect();
      const dock = p.scroller.getBoundingClientRect();
      expect(before.bottom > dock.bottom || before.top < dock.top).toBe(true);
      revealField(p.field, { top: 0, bottom: 367 });
      const after = p.selected.getBoundingClientRect();
      expect(after.top).toBeGreaterThanOrEqual(dock.top);
      expect(after.bottom).toBeLessThanOrEqual(dock.bottom);
      expect(Math.sign(p.scroller.scrollTop - scrollTop)).toBe(
        scrollTop === 89 ? 1 : -1,
      );
    } finally {
      p.remove();
    }
  });

  it.each([
    "mention",
    "link",
  ])("keeps an open %s picker's selected row inside the dock during whole-field reveal", (kind) => {
    const p = composer(true);
    if (kind === "link") {
      p.picker.removeAttribute("data-mention-picker");
      p.picker.setAttribute("data-link-picker", "");
    }
    try {
      expect(p.scroller.scrollTop).toBe(113);
      expect(p.field.getBoundingClientRect().top).toBe(31);
      expect(p.picker.getBoundingClientRect().bottom).toBe(367);
      expect(p.selected.getBoundingClientRect().bottom).toBe(366);
      expect(p.field.getAttribute("aria-activedescendant")).toBe(p.selected.id);
      p.field.focus();
      p.field.setSelectionRange(1, 1);

      revealField(p.field, { top: 0, bottom: 367 });

      expect(document.activeElement).toBe(p.field);
      expect([p.field.selectionStart, p.field.selectionEnd]).toEqual([1, 1]);

      const dock = p.scroller.getBoundingClientRect();
      const selected = p.selected.getBoundingClientRect();
      expect(selected.top).toBeGreaterThanOrEqual(Math.max(dock.top, 0));
      expect(selected.bottom).toBeLessThanOrEqual(Math.min(dock.bottom, 367));
    } finally {
      p.remove();
    }
  });
});

describe("the focused field once released", () => {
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
