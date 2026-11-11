// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { resetModifiers } from "../lib/keyBar";
import { getLiveSlotForLeaf, getSlotForLeaf } from "../lib/rendererPool";

// Every Hylla module here is the real one: the renderer pool with a real
// xterm, the session, the preferences and the settings store. Only what jsdom
// or the native side owns is answered — Tauri's IPC through its own boundary
// mock, and the browser APIs jsdom does not implement.

let writes: string[] = [];
/** Every key the settings store was asked to write, in order. */
let storedKeys: string[] = [];
/** What the desktop answers `desktop_platform` with; null refuses the call. */
let desktopOs: string | null = null;
/** True: the desktop refuses to start a shell, as on a bad cwd or shell. */
let ptyOpenFails = false;
const decoder = new TextDecoder();
/** Hosts the session containers, so a real xterm input can hold focus. */
const hosts: HTMLElement[] = [];

/** jsdom has no media queries; xterm and the layout both ask for one. */
function noMediaQueries(query: string): MediaQueryList {
  return {
    matches: false,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  } as unknown as MediaQueryList;
}

beforeEach(() => {
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { ready: Promise.resolve() },
  });
  // jsdom implements none of it; the key row observes its own width.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("matchMedia", noMediaQueries);
  writes = [];
  storedKeys = [];
  mockIPC((cmd, args) => {
    if (cmd.startsWith("plugin:event|")) return null;
    if (cmd === "hylla_app_store_set")
      storedKeys.push((args as { key: string }).key);
    if (cmd === "pty_write") writes.push(decoder.decode(args as Uint8Array));
    if (cmd === "pty_open") {
      if (ptyOpenFails)
        throw new Error("No such file or directory (os error 2)");
      return 41;
    }
    // The desktop shell a phone mirrors, answered as `attach` in
    // `src-tauri/src/modules/remote/rpc/pty.rs` answers it.
    if (cmd === "remote_pty_attach") {
      return { cols: 80, rows: 24, typingWaitLimitMs: 10_000, connection: 1 };
    }
    if (cmd === "desktop_platform") {
      // An older desktop, or a command list that does not declare it.
      if (desktopOs === null) throw new Error("desktop_platform: undeclared");
      return desktopOs;
    }
    return null;
  });
});

/** Everything a case leaves behind, put away: what each case ends with. */
async function endCase() {
  // jsdom keeps the sheet of a style element removed with its parent, which
  // a browser drops, so each terminal's rules would stay for every later
  // case. Removed one by one, first, their sheets go with them.
  for (const style of document.body.querySelectorAll("style")) style.remove();
  vi.useRealTimers();
  cleanup();
  resetModifiers();
  desktopOs = null;
  ptyOpenFails = false;
  (await import("../lib/desktopPlatform")).forgetDesktopPlatform();
  delete document.documentElement.dataset.terminalKeys;
  const mod = await import("../lib/useTerminalSession");
  for (const s of mod.terminalDebugStats().sessions)
    mod.disposeSession(s.leafId);
  clearMocks();
  for (const host of hosts.splice(0)) host.remove();
}

afterEach(endCase);

// The session module, xterm under it and the bar take seconds to import cold
// on a busy machine: paid once here, never inside a case's own timeout, so a
// case run alone by a filter is timed as one run with the file is.
// The import listens for desktop events, so IPC is answered while it runs,
// as each case's own `mockIPC` answers it.
beforeAll(async () => {
  mockIPC(() => null);
  try {
    await import("../lib/useTerminalSession");
    await import("./TerminalKeyBar");
    await import("@/app/WorkspaceLayout");
  } finally {
    clearMocks();
  }
}, 60_000);

let nextLeaf = 5000;

/** A container in the document, as a terminal pane is. */
function paneContainer(): { current: HTMLDivElement } {
  const el = document.createElement("div");
  document.body.append(el);
  hosts.push(el);
  return { current: el };
}

/**
 * A live session, its pty attached, so writes reach `pty_write`: the
 * desktop's own shell, or on a phone the desktop shell it mirrors, since the
 * phone never owns one (DL-645 item 1).
 */
async function liveLeaf(signal?: AbortSignal): Promise<number> {
  const mod = await import("../lib/useTerminalSession");
  const { isPhoneBuild } = await import("@/modules/settings/settingsSheet");
  const { desktopSession } = await import(
    "@/modules/sidebar/lib/desktopSession"
  );
  const { setLinkStatus } = await import("@/lib/remote/linkStatus");
  // A timed-out case's late body starts no session in the next case's time.
  signal?.throwIfAborted();
  const leafId = nextLeaf++;
  const container = paneContainer();
  if (isPhoneBuild()) setLinkStatus("live");
  const remote = isPhoneBuild()
    ? { ...desktopSession("iPhone"), sessionId: 41 }
    : undefined;
  renderHook(() =>
    mod.useTerminalSession({ leafId, container, visible: true, remote }),
  );
  await waitFor(() => expect(getSlotForLeaf(leafId)).not.toBeNull());
  await waitFor(() =>
    expect(
      mod.terminalDebugStats().sessions.find((s) => s.leafId === leafId)?.pty,
    ).toBe(true),
  );
  writes = [];
  return leafId;
}

/** A session whose shell the desktop refused to start, after its one retry. */
async function failedLeaf(): Promise<number> {
  const mod = await import("../lib/useTerminalSession");
  ptyOpenFails = true;
  const leafId = nextLeaf++;
  const container = paneContainer();
  renderHook(() =>
    mod.useTerminalSession({ leafId, container, visible: true }),
  );
  await waitFor(
    () =>
      expect(
        mod.terminalDebugStats().sessions.find((s) => s.leafId === leafId)
          ?.shellExited,
      ).toBe(true),
    { timeout: 5_000 },
  );
  writes = [];
  return leafId;
}

/** The leaf's real xterm, which must be bound by now. */
function termOf(leafId: number) {
  const slot = getSlotForLeaf(leafId);
  if (!slot) throw new Error("leaf has no slot");
  return slot.term;
}

/** A key from the soft keyboard reaches xterm's onData exactly so. */
const typed = (leafId: number, data: string) => termOf(leafId).input(data);

function tabsFor(leafId: number): Tab[] {
  return [
    {
      id: 1,
      kind: "terminal",
      title: "zsh",
      paneTree: { kind: "leaf", id: leafId },
      activeLeafId: leafId,
    },
    { id: 2, kind: "editor", title: "a.ts", path: "/a.ts" },
  ] as unknown as Tab[];
}

/**
 * The key bar for `leafId`. Given the case's `signal`, a case already timed
 * out renders nothing: its body runs on after the timeout, and a bar it
 * rendered then would sit beside the next case's own.
 */
async function barFor(leafId: number, signal?: AbortSignal) {
  const { ActiveTerminalKeyBar } = await import("./TerminalKeyBar");
  signal?.throwIfAborted();
  return render(
    <ActiveTerminalKeyBar tabs={tabsFor(leafId)} activeId={1} compact />,
  );
}

// Each case's terminal draws with style rules of its own. A case that leaves
// them in the document makes every later style lookup walk them all, so the
// file slows with each case it runs.
it("a case leaves no style rules behind once it ends", async () => {
  const before = document.styleSheets.length;
  await liveLeaf();
  expect(document.styleSheets.length).toBeGreaterThan(before);
  await endCase();
  expect(document.styleSheets.length).toBe(before);
});

// First in the file, so it pays the cold import of the session module.
describe("key bar with the soft keyboard up", { timeout: 60_000 }, () => {
  const realViewport = window.visualViewport;
  const realInner = window.innerHeight;
  function keyboardUp(pinnedFrame: boolean) {
    Object.defineProperty(window, "innerHeight", {
      configurable: true,
      value: 874,
    });
    Object.defineProperty(window, "visualViewport", {
      configurable: true,
      value: {
        height: 500,
        offsetTop: 0,
        addEventListener: () => {},
        removeEventListener: () => {},
      },
    });
    if (pinnedFrame) document.documentElement.dataset.keyboard = "open";
  }
  afterEach(() => {
    Object.defineProperty(window, "visualViewport", {
      configurable: true,
      value: realViewport,
    });
    Object.defineProperty(window, "innerHeight", {
      configurable: true,
      value: realInner,
    });
    delete document.documentElement.dataset.keyboard;
  });
  /** The terminal's own input, which xterm focuses on any tap. */
  function inputOf(leafId: number): HTMLTextAreaElement {
    const field = termOf(leafId).textarea;
    if (!field) throw new Error("xterm opened no input");
    return field;
  }

  /**
   * xterm focuses its input on every tap, and a focused field raises the iOS
   * keyboard, so blurring alone lasts until the reader next touches the grid
   * to read or scroll. The input keeps taking focus — the key row and a
   * hardware keyboard still type — but asks for no soft keyboard.
   */
  it("hides the keyboard so a tap on the grid does not bring it back", async () => {
    keyboardUp(true);
    const leafId = await liveLeaf();
    const field = inputOf(leafId);
    field.focus();
    await barFor(leafId);

    const hide = screen.getByRole("button", { name: "Hide keyboard" });
    expect(hide.closest('[role="toolbar"]')).not.toBeNull();
    fireEvent.click(hide);

    expect(document.activeElement).not.toBe(field);
    expect(field.getAttribute("inputmode")).toBe("none");
  });

  /**
   * The strip is the one bar above the keyboard, so its key hides the
   * keyboard for the header's search too. Putting that away is no choice
   * about the terminal's own keyboard, which a tap on the grid still raises.
   */
  it("hides another field's keyboard and leaves the terminal's own alone", async () => {
    const soft = await import("../lib/softKeyboard");
    soft.showSoftKeyboard(null, () => {});
    keyboardUp(true);
    const leafId = await liveLeaf();
    const search = document.createElement("input");
    search.setAttribute("aria-label", "Search");
    document.body.append(search);
    hosts.push(search);
    await barFor(leafId);
    act(() => search.focus());

    fireEvent.click(screen.getByRole("button", { name: "Hide keyboard" }));

    expect(document.activeElement).not.toBe(search);
    expect(soft.softKeyboardHidden()).toBe(false);
    expect(inputOf(leafId).hasAttribute("inputmode")).toBe(false);
  });

  /**
   * A leaf's renderer binds only after its fonts load, which is after the key
   * row for it has mounted: a new tab, or a desktop session the phone attaches.
   * The keyboard the reader put away must stay away on that leaf's input too,
   * or the first tap to scroll it raises the keyboard again.
   */
  it("keeps the keyboard down on a leaf whose renderer binds after its row", async () => {
    const soft = await import("../lib/softKeyboard");
    keyboardUp(true);
    const first = await liveLeaf();
    inputOf(first);
    const firstBar = await barFor(first);
    fireEvent.click(screen.getByRole("button", { name: "Hide keyboard" }));
    firstBar.unmount();
    expect(soft.softKeyboardHidden()).toBe(true);

    try {
      const leafId = nextLeaf;
      await barFor(leafId);
      expect(getSlotForLeaf(leafId)).toBeNull();
      expect(await liveLeaf()).toBe(leafId);
      await act(async () => {});

      expect(inputOf(leafId).getAttribute("inputmode")).toBe("none");
    } finally {
      soft.showSoftKeyboard(null, () => {});
    }
  });

  /**
   * The reader's choice is one choice. A second leaf already on screen beside
   * the active one — a split — must carry it before the first tap on it: the
   * row's own effect reaches that leaf only after the tap has made it active,
   * which is after its input took focus and raised the keyboard.
   */
  it("keeps the keyboard down on a split's other leaf already on screen", async () => {
    const soft = await import("../lib/softKeyboard");
    keyboardUp(true);
    const active = await liveLeaf();
    const beside = await liveLeaf();
    inputOf(active);
    const besideField = inputOf(beside);
    try {
      await barFor(active);
      fireEvent.click(screen.getByRole("button", { name: "Hide keyboard" }));
      expect(soft.softKeyboardHidden()).toBe(true);

      expect(besideField.getAttribute("inputmode")).toBe("none");

      // And back: a tap on that leaf must raise the keyboard once it is let back.
      soft.showSoftKeyboard(null, () => {});
      expect(besideField.hasAttribute("inputmode")).toBe(false);
    } finally {
      soft.showSoftKeyboard(null, () => {});
    }
  });

  /**
   * A leaf off screen keeps its slot retained, and rebinding that slot focuses
   * its input inside the acquire, before anything after it can run. A keyboard
   * put away while the leaf was off screen must already be on that input then.
   */
  it("keeps the keyboard down on a retained slot focused as it rebinds", async () => {
    const soft = await import("../lib/softKeyboard");
    const mod = await import("../lib/useTerminalSession");
    try {
      const leafId = nextLeaf++;
      const container = paneContainer();
      const view = renderHook(
        ({ visible }) => mod.useTerminalSession({ leafId, container, visible }),
        { initialProps: { visible: true } },
      );
      await waitFor(() => expect(getSlotForLeaf(leafId)).not.toBeNull());
      const field = inputOf(leafId);

      view.rerender({ visible: false });
      await waitFor(() => expect(getSlotForLeaf(leafId)).toBeNull());
      expect(getLiveSlotForLeaf(leafId)?.term.textarea).toBe(field);
      soft.hideSoftKeyboard(null);
      const focusedWith: (string | null)[] = [];
      field.addEventListener("focus", () =>
        focusedWith.push(field.getAttribute("inputmode")),
      );

      view.rerender({ visible: true });
      await waitFor(() => expect(getSlotForLeaf(leafId)).not.toBeNull());

      expect(focusedWith).toEqual(["none"]);
    } finally {
      soft.showSoftKeyboard(null, () => {});
    }
  });

  it("offers the keyboard back once it is down, and lets taps raise it again", async () => {
    keyboardUp(true);
    const leafId = await liveLeaf();
    const field = inputOf(leafId);
    const first = await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Hide keyboard" }));
    first.unmount();
    field.removeAttribute("inputmode");

    Object.defineProperty(window, "visualViewport", {
      configurable: true,
      value: {
        height: 874,
        offsetTop: 0,
        addEventListener: () => {},
        removeEventListener: () => {},
      },
    });
    await barFor(leafId);
    // A remounted row finds the choice already on the field.
    expect(field.getAttribute("inputmode")).toBe("none");
    expect(screen.queryByRole("button", { name: "Hide keyboard" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Show keyboard" }));

    expect(field.hasAttribute("inputmode")).toBe(false);
  });
});

describe("pinch zoom on the terminal surface", () => {
  const two = (gap: number) => [
    { clientX: 0, clientY: 0 },
    { clientX: gap, clientY: 0 },
  ];

  // The stack puts the surface and the key bar in one column; the pinch scales
  // the surface, so the column is what has to clip it.
  async function surfaceFor(leafId: number) {
    const { ActiveTerminalKeyBar } = await import("./TerminalKeyBar");
    const column = document.createElement("div");
    const el = document.createElement("div");
    column.append(el);
    document.body.append(column);
    const surface = { current: el };
    render(
      <ActiveTerminalKeyBar
        tabs={tabsFor(leafId)}
        activeId={1}
        compact
        surface={surface}
      />,
    );
    return el;
  }

  it("magnifies pixels while pinching and lets go on release", async () => {
    const el = await surfaceFor(await liveLeaf());
    fireEvent.touchStart(el, { touches: two(100) });
    fireEvent.touchMove(el, { touches: two(200) });
    expect(el.style.transform).toBe("scale(2)");
    fireEvent.touchEnd(el, { touches: [] });
    expect(el.style.transform).toBe("");
  });

  it("never writes a saved terminal font size, this build's or the other's", async () => {
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const el = await surfaceFor(await liveLeaf());
    const before = usePreferencesStore.getState().terminalFontSize;
    fireEvent.touchStart(el, { touches: two(100) });
    fireEvent.touchMove(el, { touches: two(260) });
    fireEvent.touchEnd(el, { touches: [] });
    await act(async () => {});
    expect(storedKeys).not.toContain("terminalFontSize");
    expect(storedKeys).not.toContain("phoneTerminalFontSize");
    expect(usePreferencesStore.getState().terminalFontSize).toBe(before);
  });

  // scale(4) on an unclipped surface paints the terminal over the key bar.
  it("clips the column it grows inside, and only while pinching", async () => {
    const el = await surfaceFor(await liveLeaf());
    const column = el.parentElement as HTMLElement;
    expect(column.style.overflow).toBe("");
    fireEvent.touchStart(el, { touches: two(100) });
    fireEvent.touchMove(el, { touches: two(400) });
    expect(el.style.transform).toBe("scale(4)");
    expect(column.style.overflow).toBe("hidden");
    fireEvent.touchEnd(el, { touches: [] });
    expect(column.style.overflow).toBe("");
  });

  it("leaves a mirrored pane to fit itself", async () => {
    const el = await surfaceFor(await liveLeaf());
    const mirror = document.createElement("div");
    mirror.dataset.mirrorScroll = "";
    el.append(mirror);
    fireEvent.touchStart(mirror, { touches: two(100) });
    fireEvent.touchMove(mirror, { touches: two(200) });
    expect(el.style.transform).toBe("");
  });
});

/**
 * A long-press on words of the phone's terminal is the system's selection. A
 * long-press where there are none opens Paste, as a text field's empty space
 * does. Paste goes the way the Keys sheet's Paste goes, one bracketed paste
 * where the program asked for it.
 */
describe("long-press on the terminal", () => {
  /** What this view's own clipboard holds; jsdom's, never the machine's. */
  let clipboardText: string | Error = "";

  beforeEach(() => {
    vi.stubEnv("MODE", "mobile");
    clipboardText = "";
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        readText: async () => {
          if (clipboardText instanceof Error) throw clipboardText;
          return clipboardText;
        },
        writeText: async (text: string) => {
          clipboardText = text;
        },
      },
    });
  });
  afterEach(() => {
    vi.unstubAllEnvs();
    Reflect.deleteProperty(navigator, "clipboard");
  });

  async function surfaceFor(leafId: number): Promise<HTMLElement> {
    const { ActiveTerminalKeyBar } = await import("./TerminalKeyBar");
    const column = document.createElement("div");
    const el = document.createElement("div");
    column.append(el);
    document.body.append(column);
    hosts.push(column);
    render(
      <ActiveTerminalKeyBar
        tabs={tabsFor(leafId)}
        activeId={1}
        compact
        surface={{ current: el }}
      />,
    );
    return el;
  }

  /** Lays the grid out at 10 x 20 px a cell from the page's top left. */
  function layOutGrid(leafId: number): void {
    const term = termOf(leafId);
    const screenEl = term.element?.querySelector(".xterm-screen");
    if (!(screenEl instanceof HTMLElement)) throw new Error("no xterm screen");
    screenEl.getBoundingClientRect = () =>
      ({
        left: 0,
        top: 0,
        right: term.cols * 10,
        bottom: term.rows * 20,
        width: term.cols * 10,
        height: term.rows * 20,
        x: 0,
        y: 0,
        toJSON: () => ({}),
      }) as DOMRect;
  }

  /** A finger held still for `ms` at (x, y), then lifted. */
  function press(el: HTMLElement, x: number, y: number, ms: number): void {
    vi.useFakeTimers();
    try {
      const finger = [{ clientX: x, clientY: y }];
      fireEvent.touchStart(el, { touches: finger, changedTouches: finger });
      act(() => {
        vi.advanceTimersByTime(ms);
      });
      fireEvent.touchEnd(el, { touches: [], changedTouches: finger });
    } finally {
      vi.useRealTimers();
    }
  }

  const bracketedOn = (leafId: number) =>
    new Promise<void>((done) => termOf(leafId).write("\x1b[?2004h", done));

  it("on empty space offers Paste, which sends the clipboard as one bracketed paste", async () => {
    const leafId = await liveLeaf();
    await bracketedOn(leafId);
    const el = await surfaceFor(leafId);
    clipboardText = "echo one\necho two";

    press(el, 400, 300, 500);
    const menu = screen.getByRole("toolbar", { name: "Edit" });
    expect(
      within(menu)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["Paste"]);

    fireEvent.click(within(menu).getByRole("button", { name: "Paste" }));
    await waitFor(() =>
      expect(writes).toEqual(["\x1b[200~echo one\recho two\x1b[201~"]),
    );
    expect(screen.queryByRole("toolbar", { name: "Edit" })).toBeNull();
  });

  it("on a word leaves the press to the system's own selection", async () => {
    const leafId = await liveLeaf();
    await new Promise<void>((done) =>
      termOf(leafId).write("hello world", done),
    );
    layOutGrid(leafId);
    const el = await surfaceFor(leafId);

    press(el, 5, 5, 500);
    // iOS selects the word, with its handles and Copy menu, in the text laid
    // over the grid; a menu of ours on top would cover them.
    expect(screen.queryByRole("toolbar", { name: "Edit" })).toBeNull();
    expect(termOf(leafId).getSelection()).toBe("");
    // Past the line's end there is no word: Paste is offered there.
    press(el, 300, 5, 500);
    expect(
      within(screen.getByRole("toolbar", { name: "Edit" }))
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["Paste"]);
    expect(writes).toEqual([]);
  });

  /** "hello world" in a grid inside the surface, its text laid over it. */
  async function laidOver() {
    const leafId = await liveLeaf();
    await new Promise<void>((done) =>
      termOf(leafId).write("hello world", done),
    );
    const term = termOf(leafId);
    const { TEXT_LAYER_CLASS, TextLayerAddon } = await import(
      "../lib/textLayer"
    );
    // This file's grids are made before the build is the phone's.
    if (!term.element?.querySelector(`.${TEXT_LAYER_CLASS}`))
      term.loadAddon(new TextLayerAddon());
    const el = await surfaceFor(leafId);
    // The grid inside the surface, as the terminal stack holds it.
    if (term.element) el.append(term.element);
    term.refresh(0, term.rows - 1);
    const row = await waitFor(() => {
      const r = term.element?.querySelector("[data-term-row]");
      expect(r?.textContent).toBe("hello world");
      return r;
    });
    if (!row?.firstChild) throw new Error("no laid-over text");
    layOutGrid(leafId);
    return { term, el, text: row.firstChild };
  }

  it("while words are selected, leaves every press to the selection", async () => {
    const { el, text } = await laidOver();
    const range = document.createRange();
    range.setStart(text, 0);
    range.setEnd(text, 5);
    document.getSelection()?.removeAllRanges();
    document.getSelection()?.addRange(range);

    // A press on a handle, or anywhere: the system's.
    press(el, 300, 5, 500);
    expect(screen.queryByRole("toolbar", { name: "Edit" })).toBeNull();

    // Control: with nothing selected the same press offers Paste.
    document.getSelection()?.removeAllRanges();
    press(el, 300, 5, 500);
    expect(screen.getByRole("toolbar", { name: "Edit" })).toBeTruthy();
  });

  /**
   * Measured on the simulator: with the terminal's input not focused, a
   * long-press on an empty row below the prompt makes iOS select the nearest
   * text above it as well, so its Copy menu and our Paste open together over
   * words the finger was never on.
   */
  it("on empty space, drops a selection the system made of nearby words", async () => {
    const { el, text } = await laidOver();
    vi.useFakeTimers();
    try {
      const finger = [{ clientX: 300, clientY: 5 }];
      fireEvent.touchStart(el, { touches: finger, changedTouches: finger });
      act(() => {
        vi.advanceTimersByTime(500);
      });
      // The system's own long-press, landing on the nearest words.
      const range = document.createRange();
      range.setStart(text, 6);
      range.setEnd(text, 11);
      document.getSelection()?.removeAllRanges();
      document.getSelection()?.addRange(range);
      act(() => {
        document.dispatchEvent(new Event("selectionchange"));
      });
      fireEvent.touchEnd(el, { touches: [], changedTouches: finger });
      act(() => {
        vi.advanceTimersByTime(1);
      });
      expect(
        within(screen.getByRole("toolbar", { name: "Edit" }))
          .getAllByRole("button")
          .map((b) => b.textContent),
      ).toEqual(["Paste"]);
      expect(document.getSelection()?.toString()).toBe("");
    } finally {
      vi.useRealTimers();
      document.getSelection()?.removeAllRanges();
    }
  });

  /**
   * Measured on the simulator: with the keyboard up, iOS gives a long-press
   * to the focused field and selects nothing. jsdom has no hit testing, so
   * the point lands where the page's own `caretRangeFromPoint` says: in
   * "world".
   */
  it("with the keyboard up, lets the input go and selects the word on lift", async () => {
    const { term, el, text } = await laidOver();
    const caret = document.createRange();
    caret.setStart(text, 8);
    Object.defineProperty(document, "caretRangeFromPoint", {
      configurable: true,
      value: () => caret,
    });
    try {
      term.focus();
      expect(document.activeElement).toBe(term.textarea);
      vi.useFakeTimers();
      const finger = [{ clientX: 85, clientY: 5 }];
      fireEvent.touchStart(el, { touches: finger, changedTouches: finger });
      act(() => {
        vi.advanceTimersByTime(500);
      });
      expect(document.activeElement).not.toBe(term.textarea);
      // Under the finger nothing is selected yet: the press would drop it.
      expect(document.getSelection()?.toString()).toBe("");
      fireEvent.touchEnd(el, { touches: [], changedTouches: finger });
      act(() => {
        vi.advanceTimersByTime(1);
      });
      expect(document.getSelection()?.toString()).toBe("world");
      expect(screen.queryByRole("toolbar", { name: "Edit" })).toBeNull();
    } finally {
      vi.useRealTimers();
      Reflect.deleteProperty(document, "caretRangeFromPoint");
      document.getSelection()?.removeAllRanges();
    }
  });

  /**
   * Output arriving while the finger is down lays the pressed row again, as
   * a status line or a spinner on it would: the word is still selected on
   * lift, from its cells, and Copy gives it.
   */
  it("with the keyboard up and output arriving, still selects the pressed word on lift", async () => {
    const { term, el, text } = await laidOver();
    const caret = document.createRange();
    caret.setStart(text, 8);
    Object.defineProperty(document, "caretRangeFromPoint", {
      configurable: true,
      value: () => caret,
    });
    try {
      term.focus();
      vi.useFakeTimers();
      const finger = [{ clientX: 85, clientY: 5 }];
      fireEvent.touchStart(el, { touches: finger, changedTouches: finger });
      act(() => {
        vi.advanceTimersByTime(500);
      });
      vi.useRealTimers();
      // A mark drawn further along the pressed row, the cursor put back.
      await new Promise<void>((done) =>
        term.write("\x1b7\x1b[1;14H!\x1b8", done),
      );
      term.refresh(0, term.rows - 1);
      await waitFor(() =>
        expect(
          term.element?.querySelector("[data-term-row]")?.textContent,
        ).toBe("hello world  !"),
      );
      // Precondition: the press's row was laid again, its old text is gone.
      expect(text.isConnected).toBe(false);
      fireEvent.touchEnd(el, { touches: [], changedTouches: finger });
      await waitFor(() =>
        expect(document.getSelection()?.toString()).toBe("world"),
      );
      const { selectedText } = await import("../lib/textLayer");
      expect(selectedText(term)).toBe("world");
      expect(screen.queryByRole("toolbar", { name: "Edit" })).toBeNull();
    } finally {
      vi.useRealTimers();
      Reflect.deleteProperty(document, "caretRangeFromPoint");
      document.getSelection()?.removeAllRanges();
    }
  });

  it("with the keyboard down, leaves a press on a word to the system", async () => {
    const { el, text } = await laidOver();
    const caret = document.createRange();
    caret.setStart(text, 8);
    Object.defineProperty(document, "caretRangeFromPoint", {
      configurable: true,
      value: () => caret,
    });
    try {
      const typing = document.activeElement;
      if (typing instanceof HTMLElement) typing.blur();
      press(el, 85, 5, 500);
      expect(document.getSelection()?.toString()).toBe("");
      expect(screen.queryByRole("toolbar", { name: "Edit" })).toBeNull();
    } finally {
      Reflect.deleteProperty(document, "caretRangeFromPoint");
    }
  });

  it("a short tap opens no menu", async () => {
    const leafId = await liveLeaf();
    const el = await surfaceFor(leafId);
    press(el, 40, 40, 200);
    expect(screen.queryByRole("toolbar", { name: "Edit" })).toBeNull();
  });

  it("a paste the shell is not there to take says so", async () => {
    const leafId = await failedLeaf();
    const el = await surfaceFor(leafId);
    clipboardText = "ls";
    press(el, 40, 40, 500);
    fireEvent.click(screen.getByRole("button", { name: "Paste" }));
    const { clipboardFailure } = await import("../lib/terminalClipboard");
    await waitFor(() =>
      expect(clipboardFailure()).toEqual({
        action: "paste",
        reason: "this terminal's shell is not running",
      }),
    );
    expect(writes).toEqual([]);
  });
});

// Each case starts a live session and walks the sheet; at a load of 37 on
// this host a walk of every group took past the default 5 s.
describe("TerminalKeyBar", { timeout: 60_000 }, () => {
  const openKeys = () =>
    fireEvent.click(screen.getByRole("button", { name: "Keys" }));
  const sheet = () => screen.getByRole("dialog", { name: "Keys" });
  const inSheet = (name: string) =>
    within(sheet()).getByRole("button", { name });
  /** Opens the group `title`, which closes any other. */
  const showGroup = (title: string) => {
    const toggle = within(sheet()).getByTestId(`terminal-keys-group-${title}`);
    if (toggle.getAttribute("aria-expanded") !== "true")
      fireEvent.click(toggle);
  };
  const GROUPS = ["Key", "Characters", "Move", "Function", "More"];

  it("shown for an active terminal tab in compact only", async () => {
    const leafId = await liveLeaf();
    const { ActiveTerminalKeyBar } = await import("./TerminalKeyBar");
    const tabs = tabsFor(leafId);
    const view = render(
      <ActiveTerminalKeyBar tabs={tabs} activeId={1} compact={false} />,
    );
    expect(screen.queryByRole("toolbar")).toBeNull();
    view.rerender(<ActiveTerminalKeyBar tabs={tabs} activeId={2} compact />);
    expect(screen.queryByRole("toolbar")).toBeNull();
    view.rerender(<ActiveTerminalKeyBar tabs={tabs} activeId={1} compact />);
    expect(screen.getByRole("toolbar", { name: "Terminal keys" })).toBeTruthy();
  });

  // The ruling: a phone the computer removed shows no "+", Keys or Compose;
  // Pair again, on the link's band, is the one way back. Paired again, the
  // bar returns.
  it("a removed phone hides +, Keys and Compose until it pairs again", async () => {
    const leafId = await liveLeaf();
    const { ActiveTerminalKeyBar } = await import("./TerminalKeyBar");
    const { setLinkRemoved } = await import("@/lib/remote/linkStatus");
    const bar = () => screen.queryByRole("toolbar", { name: "Terminal keys" });
    render(
      <ActiveTerminalKeyBar tabs={tabsFor(leafId)} activeId={1} compact />,
    );
    const before = bar() !== null;
    act(() => setLinkRemoved(true));
    const removed = {
      bar: bar(),
      keys: screen.queryByRole("button", { name: "Keys" }),
      compose: screen.queryByRole("button", { name: "Compose" }),
      add: screen.queryByTestId("terminal-keys-strip"),
    };
    act(() => setLinkRemoved(false));
    expect({ before, removed, after: bar() !== null }).toEqual({
      before: true,
      removed: { bar: null, keys: null, compose: null, add: null },
      after: true,
    });
  });

  /**
   * A standing row of fourteen keys took two rows from every terminal, and a
   * full-screen program's prompt and status lines were what it pushed out.
   * What stands now is the "+" for a file at the far left (DL-532), the way
   * in, Compose, and the keyboard's own toggle.
   */
  it("keeps one button for the keys, and none of the keys, on screen", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    const standing = within(
      screen.getByRole("toolbar", { name: "Terminal keys" }),
    ).getAllByRole("button");
    expect(
      standing.map((b) => b.getAttribute("aria-label") ?? b.textContent),
    ).toEqual(["Add file", "Keys", "Compose", "Show keyboard"]);
    expect(screen.queryByRole("dialog")).toBeNull();
    // All at the one touch size, by the shared button's own variants.
    expect(standing.map((b) => b.getAttribute("data-size"))).toEqual([
      "icon-touch",
      "touch",
      "touch",
      "icon-touch",
    ]);
  });

  it("borrows the status strip's slot, so it costs the terminal no row", async () => {
    const { setTerminalKeysSlot } = await import("../lib/keysSlot");
    const strip = document.createElement("div");
    document.body.append(strip);
    act(() => setTerminalKeysSlot(strip));
    try {
      const leafId = await liveLeaf();
      const view = await barFor(leafId);
      const bar = screen.getByRole("toolbar", { name: "Terminal keys" });
      expect(strip.contains(bar)).toBe(true);
      expect(view.container.contains(bar)).toBe(false);
    } finally {
      act(() => setTerminalKeysSlot(null));
      strip.remove();
    }
  });

  it("builds Control + C in the sheet and sends \\x03 on Send, then closes", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    const ctrl = inSheet("Control");
    fireEvent.click(ctrl);
    showGroup("Characters");
    fireEvent.click(inSheet("C"));
    expect(ctrl.getAttribute("aria-pressed")).toBe("true");
    expect(inSheet("C").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("chord-preview").textContent).toBe("⌃ + C");
    // Picking sends nothing: the chord goes when the reader says so.
    expect(writes).toEqual([]);
    fireEvent.click(inSheet("Send"));
    expect(writes).toEqual(["\x03"]);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  // Esc, Tab and the arrows are what a terminal is asked for most: with
  // nothing held they cost one tap, and the sheet stays for the next one.
  it("with nothing held, a key is sent at once and the sheet stays open", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    fireEvent.click(inSheet("Escape"));
    fireEvent.click(inSheet("Shift Tab"));
    fireEvent.click(inSheet("Tab"));
    expect(writes).toEqual(["\x1b", "\x1b[Z", "\t"]);
    expect(screen.queryByRole("dialog")).not.toBeNull();
    expect((inSheet("Send") as HTMLButtonElement).disabled).toBe(true);
  });

  /**
   * The sheet is anchored at the bottom, so a row that appears in it moves
   * every key above it. Send appearing only once Ctrl was picked moved C from
   * under the finger reaching for it, and the tap landed on U.
   */
  it("keeps every control in place when a modifier is picked", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    const names = () =>
      within(sheet())
        .getAllByRole("button")
        .map((b) => b.getAttribute("aria-label") ?? b.textContent);
    showGroup("Characters");
    const before = names();
    fireEvent.click(inSheet("Control"));
    fireEvent.click(inSheet("C"));
    expect(names()).toEqual(before);
  });

  /**
   * A finger's tap as iOS WebKit delivers it: touch and pointer events while
   * the finger is down, the pointer leaving as it lifts, then the mouse
   * events and the click a tap is turned into.
   */
  const tap = (el: HTMLElement) => {
    const touch = { pointerType: "touch", isPrimary: true, pointerId: 7 };
    const finger = [{ clientX: 1, clientY: 1 }];
    fireEvent.touchStart(el, { touches: finger, changedTouches: finger });
    fireEvent.pointerDown(el, touch);
    fireEvent.touchEnd(el, { touches: [], changedTouches: finger });
    fireEvent.pointerUp(el, touch);
    fireEvent.pointerOut(el, touch);
    fireEvent.pointerLeave(el, touch);
    fireEvent.mouseDown(el);
    fireEvent.mouseUp(el);
    fireEvent.click(el);
  };

  it("a finger's tap sends a key once, held or plain", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    tap(inSheet("Escape"));
    tap(inSheet("Tab"));
    tap(inSheet("Up"));
    expect(writes).toEqual(["\x1b", "\t", "\x1b[A"]);
  });

  /**
   * A finger's tap as iOS WebKit delivered it in the keys sheet: the press
   * and the lift, and no click after them. Arrows, which send on the press,
   * worked; everything that waited for the click did nothing.
   * Returns whether the lift's `touchend` went uncancelled.
   */
  const tapNoClick = (el: HTMLElement, lift = { clientX: 20, clientY: 20 }) => {
    const touch = { pointerType: "touch", isPrimary: true, pointerId: 9 };
    const down = { clientX: 20, clientY: 20 };
    fireEvent.pointerDown(el, { ...touch, ...down });
    fireEvent.touchStart(el, { touches: [down], changedTouches: [down] });
    fireEvent.pointerUp(el, { ...touch, ...lift });
    const uncancelled = fireEvent.touchEnd(el, {
      touches: [],
      changedTouches: [lift],
    });
    fireEvent.pointerOut(el, touch);
    fireEvent.pointerLeave(el, touch);
    return uncancelled;
  };

  it("acts on a finger's tap that no click follows: a key, a modifier, Send", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    // The tap's own click, should WebKit still send one, is cancelled.
    expect(tapNoClick(inSheet("Escape"))).toBe(false);
    expect(writes).toEqual(["\x1b"]);

    expect(tapNoClick(inSheet("Control"))).toBe(false);
    expect(inSheet("Control").getAttribute("aria-pressed")).toBe("true");
    showGroup("Characters");
    tapNoClick(inSheet("C"));
    expect(inSheet("C").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("chord-preview").textContent).toBe("⌃ + C");
    expect(writes).toEqual(["\x1b"]);

    tapNoClick(inSheet("Send"));
    expect(writes).toEqual(["\x1b", "\x03"]);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("a modifier tapped once is held once, when the click does follow", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    tap(inSheet("Control"));
    expect(inSheet("Control").getAttribute("aria-pressed")).toBe("true");
    showGroup("Characters");
    tap(inSheet("C"));
    tap(inSheet("Send"));
    expect(writes).toEqual(["\x03"]);
  });

  it("a finger that drags across a key scrolls, and sends nothing", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    tapNoClick(inSheet("Escape"), { clientX: 20, clientY: 60 });
    tapNoClick(inSheet("Control"), { clientX: 20, clientY: 60 });
    expect(writes).toEqual([]);
    expect(inSheet("Control").getAttribute("aria-pressed")).toBe("false");
  });

  /**
   * A modifier held on the sheet makes every key a pick, sent only by Send.
   * Held past the sheet closing, the sheet opened later took every tap as a
   * pick: Esc, Tab and the arrows sent nothing, and only the highlight moved.
   */
  it("lets a held modifier go when the sheet closes, however it closes", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);

    openKeys();
    tap(inSheet("Control"));
    showGroup("Characters");
    tap(inSheet("C"));
    showGroup("Key");
    tap(inSheet("Close"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    openKeys();
    tap(inSheet("Escape"));
    expect(writes).toEqual(["\x1b"]);
    expect(inSheet("Control").getAttribute("aria-pressed")).toBe("false");

    tap(inSheet("Shift"));
    // The keyboard's own Escape, which Radix reads as a dismiss.
    fireEvent.keyDown(document.activeElement ?? document.body, {
      key: "Escape",
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    openKeys();
    tap(inSheet("Tab"));
    expect(writes).toEqual(["\x1b", "\t"]);
    expect(screen.getByTestId("chord-preview").textContent).toBe(
      "Tap a key to send it.",
    );
  });

  it("an arrow repeats while held: first at 0.5 s, then every 0.1 s", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    vi.useFakeTimers();
    const up = inSheet("Up");
    fireEvent.pointerDown(up);
    expect(writes).toEqual(["\x1b[A"]);
    act(() => {
      vi.advanceTimersByTime(499);
    });
    expect(writes).toHaveLength(1);
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(writes).toHaveLength(2);
    act(() => {
      vi.advanceTimersByTime(200);
    });
    expect(writes).toHaveLength(4);
    fireEvent.pointerUp(up);
    // The click that ends the press must not add a key the hold already sent.
    fireEvent.click(up);
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(writes).toHaveLength(4);
  });

  /**
   * Found by abuse in WebKit: one thumb held ⌫ repeating while the other took
   * Control, and ⌫ went on sending plain deletes under a modifier that makes
   * every key a pick. Holding a modifier stops a key's repeat.
   */
  it("a key held repeating stops once a modifier is held", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    vi.useFakeTimers();
    const back = inSheet("Backspace");
    fireEvent.pointerDown(back, { pointerType: "touch", pointerId: 21 });
    act(() => {
      vi.advanceTimersByTime(700);
    });
    // Precondition: it repeats.
    expect(writes).toEqual(["\x7f", "\x7f", "\x7f", "\x7f"]);
    const control = inSheet("Control");
    fireEvent.pointerDown(control, { pointerType: "touch", pointerId: 22 });
    fireEvent.pointerUp(control, { pointerType: "touch", pointerId: 22 });
    fireEvent.click(control);
    expect(control.getAttribute("aria-pressed")).toBe("true");
    act(() => {
      vi.advanceTimersByTime(1_000);
    });
    expect(writes).toHaveLength(4);
    fireEvent.pointerUp(back, { pointerType: "touch", pointerId: 21 });
  });

  /**
   * ⌫ held repeating, then pressed into repeating for 0.7 s: four deletes.
   * Returns the key, still held.
   */
  const holdBackspace = () => {
    const back = inSheet("Backspace");
    fireEvent.pointerDown(back, { pointerType: "touch", pointerId: 21 });
    act(() => {
      vi.advanceTimersByTime(700);
    });
    // Precondition: it repeats.
    expect(writes).toEqual(["\x7f", "\x7f", "\x7f", "\x7f"]);
    return back;
  };

  /**
   * The sheet slides in and away, as on the phone, so it stays on the page
   * after it is closed: Radix keeps content whose exit animation has begun,
   * which it tells by the computed animation's name changing. jsdom computes
   * none, so the sheet's is given as the stylesheet's `data-[state]` rules
   * give it. Call before the sheet opens; returns the undo.
   */
  const slidesAway = () => {
    const real = window.getComputedStyle.bind(window);
    const spy = vi
      .spyOn(window, "getComputedStyle")
      .mockImplementation((el, pseudo) => {
        const style = real(el, pseudo);
        if (
          !(el instanceof HTMLElement) ||
          !("terminalKeysSheet" in el.dataset)
        )
          return style;
        return new Proxy(style, {
          get(target, prop) {
            if (prop === "animationName")
              return el.dataset.state === "closed" ? "exit" : "enter";
            const value = Reflect.get(target, prop, target);
            return typeof value === "function" ? value.bind(target) : value;
          },
        });
      });
    return () => spy.mockRestore();
  };

  /**
   * Found by abuse in WebKit at 402 pt: ⌫ held while Escape or Close put the
   * sheet away, and deletes went on reaching the terminal through the exit
   * animation, from a key no finger could press any more.
   */
  for (const how of ["Close", "Escape"] as const) {
    it(`a key held repeating sends nothing once the sheet starts closing, by ${how}`, async () => {
      const leafId = await liveLeaf();
      await barFor(leafId);
      const undo = slidesAway();
      try {
        openKeys();
        vi.useFakeTimers();
        const back = holdBackspace();
        const closing = sheet();
        if (how === "Close") tap(inSheet("Close"));
        else
          fireEvent.keyDown(document.activeElement ?? document.body, {
            key: "Escape",
          });
        // Precondition: the sheet is closing, and the held key still there.
        expect(closing.getAttribute("data-state")).toBe("closed");
        expect(back.isConnected).toBe(true);
        act(() => {
          vi.advanceTimersByTime(1_000);
        });
        expect(writes, "sent after the sheet began closing").toHaveLength(4);
        // A press landing on the closing sheet sends nothing either.
        fireEvent.pointerUp(back, { pointerType: "touch", pointerId: 21 });
        fireEvent.pointerDown(back, { pointerType: "touch", pointerId: 23 });
        fireEvent.pointerUp(back, { pointerType: "touch", pointerId: 23 });
        fireEvent.click(back);
        expect(writes, "sent by a press on the closing sheet").toHaveLength(4);
      } finally {
        undo();
      }
    });
  }

  /**
   * Found reading the code: through the exit animation only the keys were
   * guarded. A Hold key tapped then stayed held into the next open, and every
   * key there was a pick; Paste still pasted from a sheet already going.
   */
  it("nothing on a closing sheet acts, and the next open holds no key", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    // The phone's own build, which reads the view's clipboard.
    vi.stubEnv("MODE", "mobile");
    // Every clipboard read the sheet starts, so a check waits for the reads
    // to settle rather than for a span of time a loaded machine can outrun.
    const reads: Promise<string>[] = [];
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        readText: () => {
          const read = Promise.resolve("ls");
          reads.push(read);
          return read;
        },
        writeText: async () => {},
      },
    });
    /** Every read started has answered, and what it set going has run. */
    const settled = () =>
      act(async () => {
        await Promise.all(reads);
        await new Promise((done) => setTimeout(done, 0));
      });
    let undo = () => {};
    try {
      // Positive control: once its read settles, Paste on the open sheet has
      // reached the terminal, so the same wait below is long enough.
      openKeys();
      showGroup("More");
      tap(inSheet("Paste"));
      await settled();
      expect(reads).toHaveLength(1);
      expect(writes).toEqual(["ls"]);
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      writes.length = 0;

      undo = slidesAway();
      openKeys();
      showGroup("More");
      const closing = sheet();
      const paste = within(closing).getByRole("button", { name: "Paste" });
      const control = within(closing).getByRole("button", { name: "Control" });
      fireEvent.keyDown(document.activeElement ?? document.body, {
        key: "Escape",
      });
      // Precondition: the sheet is closing, and still on the page.
      expect(closing.getAttribute("data-state")).toBe("closed");
      expect(paste.isConnected).toBe(true);

      tap(control);
      tap(paste);
      await settled();
      // Soft, so each way the closing sheet still acts is told apart.
      expect
        .soft(control.getAttribute("aria-pressed"), "held while closing")
        .toBe("false");
      expect.soft(writes, "pasted from a closing sheet").toEqual([]);
      writes.length = 0;

      openKeys();
      expect
        .soft(
          inSheet("Control").getAttribute("aria-pressed"),
          "held on the next open",
        )
        .toBe("false");
      showGroup("Key");
      tap(inSheet("Escape"));
      expect(writes, "a key on the next open was a pick").toEqual(["\x1b"]);
    } finally {
      undo();
      Reflect.deleteProperty(navigator, "clipboard");
      vi.unstubAllEnvs();
    }
  });

  /**
   * Every other way a held key stops being pressable stops its repeat too:
   * the finger taken by the system, the page put away, the app left, the
   * keys folded out of sight, the terminal gone.
   */
  for (const how of [
    "pointer cancel",
    "page hidden",
    "window blur",
    "fold",
    "unmount",
  ] as const) {
    it(`a key held repeating stops on ${how}`, async () => {
      const leafId = await liveLeaf();
      const view = await barFor(leafId);
      openKeys();
      vi.useFakeTimers();
      const back = holdBackspace();
      try {
        if (how === "pointer cancel") {
          fireEvent.pointerCancel(back, {
            pointerType: "touch",
            pointerId: 21,
          });
        } else if (how === "page hidden") {
          Object.defineProperty(document, "visibilityState", {
            configurable: true,
            get: () => "hidden",
          });
          fireEvent(document, new Event("visibilitychange"));
        } else if (how === "window blur") {
          fireEvent(window, new FocusEvent("blur"));
        } else if (how === "fold") {
          fireEvent.click(within(sheet()).getByTestId("terminal-keys-fold"));
          // Precondition: folded, the keys are out of sight.
          expect(within(sheet()).queryByTestId("terminal-key-Backspace")).toBe(
            null,
          );
        } else {
          view.unmount();
        }
        act(() => {
          vi.advanceTimersByTime(1_000);
        });
        expect(writes, `sent after ${how}`).toHaveLength(4);
      } finally {
        // The document's own answer again, from its prototype.
        delete (document as { visibilityState?: unknown }).visibilityState;
      }
    });
  }

  /**
   * Which keys a keyboard has is the desktop's fact. The phone's own platform
   * is always iOS and says nothing about it, so Cmd rests on the desktop's
   * answer and is withheld when there is none.
   */
  it("offers Cmd only when the desktop says it is a Mac", async () => {
    const leafId = await liveLeaf();
    for (const [answer, offered] of [
      ["macos", true],
      ["linux", false],
      [null, false],
    ] as const) {
      desktopOs = answer;
      const { forgetDesktopPlatform } = await import("../lib/desktopPlatform");
      forgetDesktopPlatform();
      const view = await barFor(leafId);
      openKeys();
      await act(async () => {});
      expect(
        within(sheet()).queryByRole("button", { name: "Command" }) !== null,
      ).toBe(offered);
      view.unmount();
    }
  });

  /**
   * A desktop paired before it could say what it is refuses the question.
   * Updated, it answers, and the phone asks again on the link that comes back
   * rather than waiting for the terminal to be closed and opened.
   */
  it("offers Cmd once an updated desktop answers on a new link", async () => {
    const { setLinkStatus } = await import("@/lib/remote/linkStatus");
    const { forgetDesktopPlatform } = await import("../lib/desktopPlatform");
    forgetDesktopPlatform();
    desktopOs = null;
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    await act(async () => {});
    expect(within(sheet()).queryByRole("button", { name: "Command" })).toBe(
      null,
    );

    desktopOs = "macos";
    await act(async () => {
      setLinkStatus("lost");
      setLinkStatus("live");
    });

    await waitFor(() => expect(inSheet("Command")).toBeTruthy());
  });

  it("says why a Cmd chord cannot be sent, and sends the ones a terminal gets", async () => {
    desktopOs = "macos";
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    await waitFor(() => expect(inSheet("Command")).toBeTruthy());
    fireEvent.click(inSheet("Command"));
    showGroup("Characters");
    fireEvent.click(inSheet("D"));
    expect((inSheet("Send") as HTMLButtonElement).disabled).toBe(true);
    expect(within(sheet()).getByRole("alert").textContent).toMatch(/Mac keeps/);

    // Cmd+Left is the line's start, sent as the Mac's own terminal sends it.
    showGroup("Key");
    fireEvent.click(inSheet("Left"));
    fireEvent.click(inSheet("Send"));
    expect(writes).toEqual(["\x1bOH"]);
  });

  /**
   * The chords the sheet's Enter and Backspace are there for, held and sent
   * from the sheet, as the Mac's own terminal sends them at a prompt: Command
   * Delete clears the line, Option Delete the word behind, and Shift or
   * Option Return is a new line in an agent's prompt.
   */
  it.for([
    ["Command", "Backspace", "\x1bOF\x15"],
    ["Option", "Backspace", "\x17"],
    ["Shift", "Enter", "\x1b\r"],
    ["Option", "Enter", "\x1b\r"],
  ] as const)("sends %s %s as the Mac does", async ([hold, key, bytes], {
    signal,
  }) => {
    desktopOs = "macos";
    const leafId = await liveLeaf(signal);
    const view = await barFor(leafId, signal);
    fireEvent.click(
      within(view.container).getByRole("button", { name: "Keys" }),
    );
    await waitFor(() => expect(inSheet("Command")).toBeTruthy());
    fireEvent.click(inSheet(hold));
    fireEvent.click(inSheet(key));
    fireEvent.click(inSheet("Send"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(writes).toEqual([bytes]);
  });

  it("sends Control C on one tap, nothing held", async ({ signal }) => {
    desktopOs = "macos";
    const leafId = await liveLeaf(signal);
    const view = await barFor(leafId, signal);
    fireEvent.click(
      within(view.container).getByRole("button", { name: "Keys" }),
    );
    fireEvent.click(inSheet("Control C"));
    expect(writes).toEqual(["\x03"]);
  });

  it("holds Control for the next key typed on the soft keyboard", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    fireEvent.click(inSheet("Control"));
    fireEvent.click(inSheet("Type the key"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const held = screen.getByRole("button", {
      name: /Control held for the next key/,
    });
    // The mark is drawn in the font that has it; the strip's own word is not.
    const marks = held.querySelector("[data-key-marks]");
    expect(marks?.textContent).toBe("⌃");
    expect(marks?.classList.contains("font-keys")).toBe(true);
    expect(held.classList.contains("font-mono")).toBe(false);
    // The soft keyboard's letter arrives through xterm's onData.
    act(() => typed(leafId, "c"));
    act(() => typed(leafId, "c"));
    expect(writes).toEqual(["\x03", "c"]);
    expect(screen.getByRole("button", { name: "Keys" })).toBeTruthy();
  });

  /**
   * Return is on the phone's keyboard, not the sheet, so Shift+Return (a new
   * line in an agent's prompt) is Shift held on the sheet and Return typed.
   */
  it("holds Shift for the phone's own Return: a new line, not a submit", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    fireEvent.click(inSheet("Shift"));
    fireEvent.click(inSheet("Type the key"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(
      screen.getByRole("button", { name: /Shift held for the next key/ }),
    ).toBeTruthy();
    act(() => typed(leafId, "\r"));
    act(() => typed(leafId, "\r"));
    expect(writes).toEqual(["\x1b\r", "\r"]);
  });

  /**
   * The keys a terminal is driven with, named as the desktop's own keys are:
   * the ones a phone keyboard lacks, and Return, Delete and the space bar,
   * which a chord such as Command Delete needs on the sheet where the
   * modifier is held.
   */
  it("offers the keys a terminal is driven with, each sending its own bytes", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    const added: [string, string[]][] = [
      ["Key", ["Control C", "Forward Delete", "Enter", "Backspace", "Space"]],
      [
        "Characters",
        [
          "C",
          "K",
          "Vertical Bar",
          "Slash",
          "Hyphen",
          "Tilde",
          "Backtick",
          "Backslash",
        ],
      ],
      [
        "Move",
        [
          "Page Up",
          "Page Down",
          "Home",
          "End",
          "Control Home",
          "Control End",
          "Insert",
        ],
      ],
      ["Function", Array.from({ length: 12 }, (_, i) => `F${i + 1}`)],
    ];
    for (const [title, names] of added) {
      showGroup(title);
      for (const name of names) expect(inSheet(name)).toBeTruthy();
    }
    showGroup("Move");
    fireEvent.click(inSheet("Page Up"));
    fireEvent.click(inSheet("Control End"));
    fireEvent.click(inSheet("Insert"));
    showGroup("Function");
    fireEvent.click(inSheet("F5"));
    showGroup("Characters");
    fireEvent.click(inSheet("Vertical Bar"));
    fireEvent.click(inSheet("Backslash"));
    showGroup("Key");
    fireEvent.click(inSheet("Forward Delete"));
    fireEvent.click(inSheet("Control C"));
    fireEvent.click(inSheet("Enter"));
    fireEvent.click(inSheet("Space"));
    expect(writes).toEqual([
      "\x1b[5~",
      "\x1b[1;5F",
      "\x1b[2~",
      "\x1b[15~",
      "|",
      "\\",
      "\x1b[3~",
      "\x03",
      "\r",
      " ",
    ]);
  });

  /**
   * A key shows the short mark the keyboard itself prints, never words: a
   * Mac's are its symbols; a desktop that is not one prints Ctrl and Alt.
   * Each key's name, which a screen reader says, stays the word.
   */
  it("labels the modifiers with the desktop keyboard's own marks", async () => {
    const leafId = await liveLeaf();
    const { forgetDesktopPlatform } = await import("../lib/desktopPlatform");
    for (const [answer, labels] of [
      ["macos", ["⌃", "⌥", "⇧", "⌘"]],
      [null, ["⌃", "⌥", "⇧"]],
      ["linux", ["Ctrl", "Alt", "⇧"]],
    ] as const) {
      desktopOs = answer;
      forgetDesktopPlatform();
      const view = await barFor(leafId);
      openKeys();
      await act(async () => {});
      const hold = within(sheet()).getByRole("region", { name: "Hold" });
      expect(
        within(hold)
          .getAllByRole("button")
          .map((b) => b.textContent),
      ).toEqual(labels);
      expect(
        within(hold)
          .getAllByRole("button")
          .map((b) => b.getAttribute("aria-label")),
      ).toEqual(
        // "Ctrl" is what a voice command says to press it (WCAG 2.5.3).
        answer === "linux"
          ? ["Ctrl, control", "Alt", "Shift"]
          : ["Control", "Option", "Shift", "Command"].slice(0, labels.length),
      );
      if (answer !== "linux") {
        expect(sheet().textContent).not.toMatch(/\bAlt\b|\bCtrl\b|\bCmd\b/);
      }
      view.unmount();
    }
  });

  /**
   * WCAG 2.5.3 Label in Name: a voice command names a control by the words it
   * shows, so every button's name holds them, the shortened ones ("Chars",
   * "Fn", "Ctrl") first. Marks such as ⌃ and ← are symbols and need not.
   */
  it.each([
    ["macos", "a Mac"],
    ["linux", "another desktop"],
  ] as const)("names every button by the words it shows, on %s (%s)", async (answer, _desktop) => {
    desktopOs = answer;
    const leafId = await liveLeaf();
    await barFor(leafId);
    const { nameHoldsLabel } = await import("@/lib/labelInName");
    const checked: string[] = [];
    const check = (buttons: HTMLElement[]) => {
      for (const b of buttons) {
        const shown = b.textContent ?? "";
        const name = b.getAttribute("aria-label") ?? shown;
        expect(nameHoldsLabel(shown, name), `"${name}" lacks "${shown}"`).toBe(
          true,
        );
        checked.push(name);
      }
    };
    // Something held, so the Keys button shows its marks.
    openKeys();
    await waitFor(() =>
      expect(
        inSheet(answer === "linux" ? "Ctrl, control" : "Control"),
      ).toBeTruthy(),
    );
    fireEvent.click(inSheet(answer === "linux" ? "Ctrl, control" : "Control"));
    fireEvent.click(inSheet("Type the key"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    check(
      within(
        screen.getByRole("toolbar", { name: "Terminal keys" }),
      ).getAllByRole("button"),
    );
    // Its name now says what is held, so it is found by its id.
    fireEvent.click(screen.getByTestId("terminal-keys-open"));
    for (const title of GROUPS) {
      showGroup(title);
      check(within(sheet()).getAllByRole("button"));
    }
    expect(checked).toEqual(
      expect.arrayContaining(
        answer === "linux"
          ? [
              "Ctrl, keys. Control held for the next key.",
              "Ctrl, control",
              "Ctrl C, control C",
              "Ctrl, control Home",
              "Chars, hide Characters keys",
              "Fn, hide Function keys",
            ]
          : ["Chars, hide Characters keys", "Fn, hide Function keys", "Insert"],
      ),
    );
  });

  it("labels every key with a mark, and keeps the word as its name", async () => {
    desktopOs = "macos";
    const { forgetDesktopPlatform } = await import("../lib/desktopPlatform");
    forgetDesktopPlatform();
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    await waitFor(() => expect(inSheet("Command")).toBeTruthy());
    const group = (name: string) =>
      within(within(sheet()).getByRole("region", { name }))
        .getAllByRole("button")
        .map((b) => [b.textContent, b.getAttribute("aria-label")]);
    expect(group("Key")).toEqual([
      ["⎋", "Escape"],
      ["⌃C", "Control C"],
      // ⇥ is an icon, not a character (the test above).
      ["", "Tab"],
      ["⇧", "Shift Tab"],
      ["←", "Left"],
      ["↓", "Down"],
      ["↑", "Up"],
      ["→", "Right"],
      ["⌦", "Forward Delete"],
      ["↩︎", "Enter"],
      ["⌫", "Backspace"],
      // ␣ is drawn too, as ⇥ is.
      ["", "Space"],
    ]);
    showGroup("Characters");
    expect(group("Characters")).toEqual([
      ...["C", "D", "Z", "L", "R", "A", "E", "U", "W", "K"].map((c) => [c, c]),
      ["|", "Vertical Bar"],
      ["/", "Slash"],
      ["-", "Hyphen"],
      ["~", "Tilde"],
      ["`", "Backtick"],
      ["\\", "Backslash"],
    ]);
    showGroup("Move");
    expect(group("Move")).toEqual([
      ["↖︎", "Home"],
      ["↘︎", "End"],
      ["⇞", "Page Up"],
      ["⇟", "Page Down"],
      ["⌃↖︎", "Control Home"],
      ["⌃↘︎", "Control End"],
      ["Ins", "Insert"],
    ]);
    // No key carries a word where its mark fits, in any group.
    const words = GROUPS.flatMap((title) => {
      showGroup(title);
      return (
        within(sheet())
          .getAllByRole("button")
          .filter((b) => b.closest("[data-keys-hold], section") !== null)
          .map((b) => b.textContent ?? "")
          // F-keys and Ins are the legends a keyboard prints.
          .filter((t) => /[a-z]{2,}/i.test(t) && !/^(?:F\d+|Ins)$/.test(t))
      );
    });
    // Control: the walk reached the group whose buttons are words.
    expect(words).toContain("Redraw");
    expect(
      words.filter((w) => !["Paste", "Compose", "Redraw"].includes(w)),
    ).toEqual([]);
  });

  /**
   * ⇥ drew at about half a letter's height on the phone: no font iOS falls
   * back to draws it larger. Tab's mark is an icon sized by the text, as the
   * marks beside it are; Shift Tab keeps Shift's own mark before it.
   */
  it("draws Tab's mark as an icon that grows with the text", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    await waitFor(() => expect(inSheet("Tab")).toBeTruthy());
    for (const [name, text] of [
      ["Tab", ""],
      ["Shift Tab", "⇧"],
    ]) {
      const button = inSheet(name);
      const icons = button.querySelectorAll('svg[data-key-mark="tab"]');
      expect({ name, text: button.textContent, icons: icons.length }).toEqual({
        name,
        text,
        icons: 1,
      });
      const icon = icons[0];
      // Read out by the key's name, never as a picture of its own.
      expect(icon.getAttribute("aria-hidden")).toBe("true");
      // Sized in em, so the largest text size draws it larger too.
      expect(icon.getAttribute("class") ?? "").toMatch(/\bsize-\[[\d.]+em\]/);
    }
  });

  /**
   * iOS draws a mark that has an emoji form, such as Home's ↖, as a coloured
   * picture unless the text asks for the plain form (U+FE0E). Seen on the
   * simulator: Home and End were blue tiles among the drawn marks.
   */
  it("asks for the plain form of every mark that has an emoji form", async () => {
    desktopOs = "macos";
    const { forgetDesktopPlatform } = await import("../lib/desktopPlatform");
    forgetDesktopPlatform();
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    await waitFor(() => expect(inSheet("Command")).toBeTruthy());
    const marks = GROUPS.flatMap((title) => {
      showGroup(title);
      return within(sheet())
        .getAllByRole("button")
        .map((b) => b.textContent ?? "");
    });
    const pictures = marks.filter((t) =>
      /\p{Extended_Pictographic}(?!︎)/u.test(t),
    );
    // Control: the sheet does hold marks that have an emoji form.
    expect(marks.some((t) => /\p{Extended_Pictographic}/u.test(t))).toBe(true);
    expect(pictures).toEqual([]);
  });

  /**
   * The sheet takes the bottom of the screen as the keyboard does. The
   * terminal must read it the same way, or opening the sheet resizes the
   * program it was opened to send a key to.
   */
  it("marks the screen while the sheet is open, and unmarks it on close", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    const root = document.documentElement;
    expect(root.dataset.terminalKeys).toBeUndefined();
    openKeys();
    expect(root.dataset.terminalKeys).toBe("open");
    fireEvent.click(inSheet("Close"));
    expect(root.dataset.terminalKeys).toBeUndefined();
  });

  /**
   * The sheet stood over most of the terminal, so an arrow pressed in it
   * moved a cursor no one could see. One group of keys is open at a time:
   * opening one closes the other, and the open one closes again.
   */
  it("opens one group of keys at a time", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    const open = () =>
      GROUPS.filter(
        (t) =>
          within(sheet())
            .getByTestId(`terminal-keys-group-${t}`)
            .getAttribute("aria-expanded") === "true",
      );
    const regions = () =>
      within(sheet())
        .queryAllByRole("region")
        .map((r) => r.getAttribute("aria-labelledby"))
        .map((id) => (id ? document.getElementById(id)?.textContent : null));
    // The arrows' group first: they are what the sheet is opened for.
    expect(open()).toEqual(["Key"]);
    expect(regions()).toEqual(["Hold", "Key"]);
    expect(inSheet("Left")).toBeTruthy();

    fireEvent.click(within(sheet()).getByTestId("terminal-keys-group-Move"));
    expect(open()).toEqual(["Move"]);
    expect(regions()).toEqual(["Hold", "Move"]);
    expect(within(sheet()).queryByRole("button", { name: "Left" })).toBeNull();
    // The open group's toggle says which part it shows.
    const move = within(sheet()).getByTestId("terminal-keys-group-Move");
    const shown = move.getAttribute("aria-controls");
    expect(
      shown && document.getElementById(shown)?.contains(inSheet("Home")),
    ).toBe(true);
    expect(move.getAttribute("aria-label")).toBe("Move, hide Move keys");
    expect(move.textContent).toBe("Move");
    // WCAG 2.5.3, read alike: every group's name leads with the word it
    // shows, then what a press does, whether the word is shortened or not.
    const groupNames = GROUPS.map((t) => {
      const b = within(sheet()).getByTestId(`terminal-keys-group-${t}`);
      return [b.textContent, b.getAttribute("aria-label")];
    });
    expect(groupNames).toEqual([
      ["Key", "Key, show Key keys"],
      ["Chars", "Chars, show Characters keys"],
      ["Move", "Move, hide Move keys"],
      ["Fn", "Fn, show Function keys"],
      ["More", "More, show More keys"],
    ]);

    fireEvent.click(move);
    expect(open()).toEqual([]);
    expect(regions()).toEqual(["Hold"]);
  });

  /**
   * Folded, the sheet is one line, so the terminal above it can be scrolled
   * and read; unfolded, the keys come back as they were, with what was held
   * still held.
   */
  it("folds to one line and comes back with what is held", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    tap(inSheet("Control"));
    const fold = within(sheet()).getByTestId("terminal-keys-fold");
    expect(fold.getAttribute("aria-label")).toBe("Hide keys");

    fireEvent.click(fold);
    expect(within(sheet()).queryByRole("button", { name: "Left" })).toBeNull();
    expect(within(sheet()).queryByRole("button", { name: "Send" })).toBeNull();
    expect(
      within(sheet()).queryByRole("group", { name: "Key groups" }),
    ).toBeNull();
    // What is held stays in sight on the one line, with the way back.
    expect(sheet().querySelector("[data-key-marks]")?.textContent).toBe("⌃");
    expect(inSheet("Show keys")).toBeTruthy();
    expect(inSheet("Close")).toBeTruthy();
    expect(document.documentElement.dataset.terminalKeys).toBe("open");

    fireEvent.click(inSheet("Show keys"));
    expect(inSheet("Control").getAttribute("aria-pressed")).toBe("true");
    showGroup("Characters");
    tap(inSheet("C"));
    tap(inSheet("Send"));
    expect(writes).toEqual(["\x03"]);
  });

  // DL-564: the sheet's top line is its fold bar, the whole of it. Its own
  // controls, a held key and Close, keep their presses.
  it("folds from its whole top line, never from a key held on it or from Close", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    const fold = within(sheet()).getByTestId("terminal-keys-fold");
    const bar = fold.closest<HTMLElement>("[data-fold-bar]");
    if (bar === null) throw new Error("the sheet's top line is no fold bar");
    expect(bar.hasAttribute("data-keys-head")).toBe(true);
    // The arrow is the last thing on the line, after Close.
    const parts = bar.querySelectorAll("[data-keys-close], [data-fold-arrow]");
    expect(parts[parts.length - 1]?.hasAttribute("data-fold-arrow")).toBe(true);

    tap(inSheet("Control"));
    expect(inSheet("Control").getAttribute("aria-pressed")).toBe("true");
    expect(fold.getAttribute("aria-expanded")).toBe("true");

    // The room between the held keys and Close folds it.
    tap(bar);
    expect(fold.getAttribute("aria-expanded")).toBe("false");
    expect(within(sheet()).queryByRole("button", { name: "Left" })).toBeNull();
    // Folded, its word opens it again.
    tap(within(bar).getByText("Keys"));
    expect(fold.getAttribute("aria-expanded")).toBe("true");
    expect(inSheet("Left")).toBeTruthy();
    expect(inSheet("Control").getAttribute("aria-pressed")).toBe("true");

    tap(inSheet("Close"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("opens unfolded, however it was put away", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openKeys();
    fireEvent.click(within(sheet()).getByTestId("terminal-keys-fold"));
    tap(inSheet("Close"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    openKeys();
    expect(inSheet("Left")).toBeTruthy();
  });

  describe("beside a terminal that stays free to touch", () => {
    const realViewport = window.visualViewport;
    const realInner = window.innerHeight;
    let listeners: (() => void)[] = [];
    const viewport = { height: 874 };
    /** The visible screen, `height` tall, as the keyboard leaves it. */
    function screenOf(height: number) {
      viewport.height = height;
      act(() => {
        for (const fn of listeners) fn();
      });
    }
    beforeEach(() => {
      listeners = [];
      viewport.height = 874;
      Object.defineProperty(window, "innerHeight", {
        configurable: true,
        value: 874,
      });
      Object.defineProperty(window, "visualViewport", {
        configurable: true,
        value: {
          get height() {
            return viewport.height;
          },
          offsetTop: 0,
          addEventListener: (_: string, fn: () => void) => listeners.push(fn),
          removeEventListener: () => {},
        },
      });
    });
    afterEach(() => {
      Object.defineProperty(window, "visualViewport", {
        configurable: true,
        value: realViewport,
      });
      Object.defineProperty(window, "innerHeight", {
        configurable: true,
        value: realInner,
      });
    });

    /**
     * A finger on the terminal reads or scrolls it, and the terminal taking
     * focus back is not the reader either: neither puts the keys away. The
     * keyboard coming up is the reader typing again, and does.
     */
    it("stays for a touch or focus on the terminal, and goes as the keyboard rises", async () => {
      // Opened from typing: the keyboard is still sliding away.
      screenOf(500);
      const leafId = await liveLeaf();
      await barFor(leafId);
      openKeys();
      screenOf(500);
      screenOf(874);
      expect(screen.queryByRole("dialog")).not.toBeNull();
      // The page behind takes a finger: a modal sheet turns that off.
      expect(document.body.style.pointerEvents).not.toBe("none");
      expect(sheet().getAttribute("aria-modal")).toBeNull();

      const field = termOf(leafId).textarea;
      if (!field) throw new Error("xterm opened no input");
      fireEvent.pointerDown(field);
      act(() => field.focus());
      await act(async () => {});
      expect(screen.queryByRole("dialog")).not.toBeNull();

      screenOf(500);
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(document.documentElement.dataset.terminalKeys).toBeUndefined();
    });
  });

  const openCompose = () => {
    openKeys();
    showGroup("More");
    fireEvent.click(inSheet("Compose"));
  };

  it("compose_send_pastes_then_presses_return", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    // The shell turns bracketed paste on, as zsh and bash do at a prompt.
    await new Promise<void>((done) =>
      termOf(leafId).write("\x1b[?2004h", done),
    );
    expect(termOf(leafId).modes.bracketedPasteMode).toBe(true);
    openCompose();
    const box = screen.getByRole("textbox", { name: "Compose" });
    fireEvent.change(box, { target: { value: "fix the bug\nthen test" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(writes).toEqual(["\x1b[200~fix the bug\rthen test\x1b[201~\r"]);
    expect(screen.queryByRole("textbox", { name: "Compose" })).toBeNull();
  });

  it("compose_insert_pastes_without_return", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openCompose();
    const box = screen.getByRole("textbox", { name: "Compose" });
    fireEvent.change(box, { target: { value: "git status" } });
    fireEvent.click(screen.getByRole("button", { name: "Insert" }));
    expect(writes).toEqual(["git status"]);
    expect(screen.queryByRole("textbox", { name: "Compose" })).toBeNull();
  });

  /**
   * Dictation, and a keyboard that types for the reader (Wispr Flow), put
   * text in the box with no key pressed, and the event that says so can come
   * late or not at all. What goes is what the box shows when Insert is tapped.
   */
  function showInBox(box: HTMLElement, text: string): void {
    const set = Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      "value",
    )?.set;
    if (!set) throw new Error("no value setter on a textarea");
    set.call(box, text);
  }

  it("compose_insert_sends_dictated_text_no_event_reported", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    const box = screen.getByRole("textbox", { name: "Compose" });
    showInBox(box, "dictated words");
    fireEvent.click(screen.getByRole("button", { name: "Insert" }));
    expect(writes).toEqual(["dictated words"]);
    expect(screen.queryByRole("textbox", { name: "Compose" })).toBeNull();
  });

  it("compose_send_sends_dictated_text_no_event_reported", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    showInBox(
      screen.getByRole("textbox", { name: "Compose" }),
      "dictated words",
    );
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(writes).toEqual(["dictated words\r"]);
  });

  it("compose_insert_with_an_empty_box_says_so_and_stays_open", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    fireEvent.click(screen.getByRole("button", { name: "Insert" }));
    expect(writes).toEqual([]);
    const box = screen.getByRole("textbox", { name: "Compose" });
    const note = screen.getByText("Nothing to insert");
    expect(note.getAttribute("role")).toBe("status");
    // The note is part of the box's description, so a screen reader hears it.
    expect(box.getAttribute("aria-describedby")).toBe(note.id);
    // Text arriving by any route clears it.
    fireEvent.input(box, { target: { value: "a" } });
    expect(screen.queryByText("Nothing to insert")).toBe(null);
  });

  it("compose_send_with_an_empty_box_says_so_and_stays_open", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(writes).toEqual([]);
    const box = screen.getByRole("textbox", { name: "Compose" });
    const note = screen.getByText("Nothing to send");
    expect(note.getAttribute("role")).toBe("status");
    expect(box.getAttribute("aria-describedby")).toBe(note.id);
    expect(document.activeElement).toBe(box);
  });

  // A keyboard that types for the reader may report its text with an input
  // event and no key at all; that text goes too. This route worked before the
  // box was read directly, so it guards against breaking it, and does not
  // tell the box read apart: the two "no_event_reported" cases above do.
  it("compose_insert_sends_text_an_input_event_brought_with_no_key", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    const box = screen.getByRole("textbox", { name: "Compose" });
    const keys: string[] = [];
    for (const type of ["keydown", "keypress", "keyup"]) {
      box.addEventListener(type, (e) => keys.push((e as KeyboardEvent).key));
    }
    showInBox(box, "Flow wrote this");
    act(() => {
      box.dispatchEvent(
        new InputEvent("input", {
          bubbles: true,
          inputType: "insertText",
          data: "Flow wrote this",
        }),
      );
    });
    fireEvent.click(screen.getByRole("button", { name: "Insert" }));
    expect(keys).toEqual([]);
    expect(writes).toEqual(["Flow wrote this"]);
  });

  // A shell that never started takes no bytes. The message is the reader's
  // work: it stays in the box, and the box says why it did not go.
  for (const [button, enter] of [
    ["Insert", false],
    ["Send", true],
  ] as const) {
    it(`compose_${button.toLowerCase()}_onto_a_shell_that_is_not_running_keeps_the_text`, async () => {
      const leafId = await failedLeaf();
      await barFor(leafId);
      fireEvent.click(screen.getByRole("button", { name: "Compose" }));
      const box = screen.getByRole<HTMLTextAreaElement>("textbox", {
        name: "Compose",
      });
      fireEvent.change(box, { target: { value: "keep this" } });
      fireEvent.click(screen.getByRole("button", { name: button }));
      expect(writes).toEqual([]);
      const still = screen.getByRole<HTMLTextAreaElement>("textbox", {
        name: "Compose",
      });
      expect(still.value).toBe("keep this");
      const note = screen.getByRole("status");
      expect(note.textContent).toBe(
        enter ? "Not sent: no shell" : "Not inserted: no shell",
      );
      expect(still.getAttribute("aria-describedby")).toBe(note.id);
    });
  }

  // DL-453: reachable only through the Keys sheet is broken.
  it("compose_opens_in_one_tap_from_the_bar_with_the_box_focused", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    const bar = screen.getByRole("toolbar", { name: "Terminal keys" });
    const compose = within(bar).getByRole("button", { name: "Compose" });
    expect(compose.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(compose);
    const box = screen.getByRole("textbox", { name: "Compose" });
    expect(document.activeElement).toBe(box);
    expect(compose.getAttribute("aria-expanded")).toBe("true");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  // An empty box with no words in it gave no hint what it was for.
  it("compose_box_is_named_and_says_what_to_do_while_empty", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    const bar = screen.getByRole("toolbar", { name: "Terminal keys" });
    fireEvent.click(within(bar).getByRole("button", { name: "Compose" }));
    const box = screen.getByRole("textbox", { name: "Compose" });
    expect(box.getAttribute("placeholder")).toBe(
      "Type here, then Insert or Send",
    );
  });

  // It announces aria-expanded, so a screen-reader user expects it to collapse.
  it("compose_bar_button_closes_the_box_on_a_second_tap", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    const bar = screen.getByRole("toolbar", { name: "Terminal keys" });
    const compose = within(bar).getByRole("button", { name: "Compose" });
    fireEvent.click(compose);
    expect(screen.getByRole("textbox", { name: "Compose" })).toBeTruthy();
    fireEvent.click(compose);
    expect(screen.queryByRole("textbox", { name: "Compose" })).toBeNull();
    expect(compose.getAttribute("aria-expanded")).toBe("false");
  });

  it("compose_stays_in_the_keys_sheet", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    openCompose();
    expect(screen.getByRole("textbox", { name: "Compose" })).toBe(
      document.activeElement,
    );
  });

  // DL-453 item 4: Compose is a writing app's keyboard unless told otherwise.
  it("compose_field_autocorrects_by_default", async () => {
    const leafId = await liveLeaf();
    await barFor(leafId);
    fireEvent.click(screen.getByRole("button", { name: "Compose" }));
    const box = screen.getByRole("textbox", { name: "Compose" });
    expect(box.getAttribute("autocorrect")).toBe("on");
    expect(box.getAttribute("autocapitalize")).toBe("sentences");
    expect(box.getAttribute("spellcheck")).toBe("true");
  });

  it("compose_field_is_raw_when_the_setting_is_off", async () => {
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    usePreferencesStore.setState({ terminalComposeAutocorrect: false });
    try {
      const leafId = await liveLeaf();
      await barFor(leafId);
      fireEvent.click(screen.getByRole("button", { name: "Compose" }));
      const box = screen.getByRole("textbox", { name: "Compose" });
      expect(box.getAttribute("autocorrect")).toBe("off");
      expect(box.getAttribute("autocapitalize")).toBe("off");
    } finally {
      usePreferencesStore.setState({ terminalComposeAutocorrect: true });
    }
  });
});

describe("key bar is decided by the build, never the window width", () => {
  afterEach(() => {
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
  });

  /**
   * The bar at a phone's width. Given the case's `signal`, a case already
   * timed out renders nothing: its late bar would sit beside the next case's.
   */
  async function atPhoneWidth(signal: AbortSignal) {
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query.includes("max-width"),
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }));
    const leafId = await liveLeaf(signal);
    const { ActiveTerminalKeyBar } = await import("./TerminalKeyBar");
    const { useCompactLayout } = await import("@/app/WorkspaceLayout");
    function Surface() {
      const compact = useCompactLayout();
      return (
        <ActiveTerminalKeyBar
          tabs={tabsFor(leafId)}
          activeId={1}
          compact={compact}
        />
      );
    }
    signal.throwIfAborted();
    render(<Surface />);
  }

  it("desktop build at 400px renders no key bar", async ({ signal }) => {
    await atPhoneWidth(signal);
    expect(screen.queryByRole("toolbar", { name: "Terminal keys" })).toBeNull();
  });

  it("mobile build at 400px renders the key bar", async ({ signal }) => {
    vi.stubEnv("MODE", "mobile");
    await atPhoneWidth(signal);
    expect(screen.getByRole("toolbar", { name: "Terminal keys" })).toBeTruthy();
  });
});
