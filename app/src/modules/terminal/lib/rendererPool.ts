import { resolveFontFamily } from "@/lib/fonts";
import {
  type TerminalFont,
  terminalFont,
} from "@/modules/settings/fontSettings";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { buildTerminalTheme } from "@/styles/terminalTheme";
import { openUrl } from "@tauri-apps/plugin-opener";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { SerializeAddon } from "@xterm/addon-serialize";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import { type FontWeight, Terminal } from "@xterm/xterm";
import { resyncScrollArea } from "./cellSize";
import { installDomCharMeasure } from "./charMeasure";
import { shouldCursorBlink } from "./cursorBlink";
import { terminalShellRewrite } from "./keymap";
import { takePhoneKey } from "./phoneTyping";
import {
  readTerminalClipboard,
  writeTerminalClipboard,
} from "./terminalClipboard";
import { loadTerminalFace, terminalStack } from "./terminalFace";
import { copyOnPhoneKey, TextLayerAddon } from "./textLayer";
import { endTouchSelectionOnEscape } from "./touchSelection";
import { APP_DRAWS_TOUCH_SELECTION } from "./touchSelectionSwitch";

export const POOL_MAX_SIZE = 5;
const FIT_DEBOUNCE_MS = 8;
const PTY_RESIZE_DEBOUNCE_MS = 256;
const SNAPSHOT_SCROLLBACK_CAP = 5_000;

export type SlotAdapter = {
  resolveLeaf(leafId: number): LeafBridge | null;
  evictLeaf(leafId: number): void;
  isLeafFocused(leafId: number): boolean;
  isLeafBlocks(leafId: number): boolean;
  isLeafBusy(leafId: number): boolean;
  isLeafVisible(leafId: number): boolean;
  storeSnapshot(leafId: number, out: SerializeOutput): void;
};

export type LeafBridge = {
  writeToPty(data: string): void;
  // Why typing sent now would reach no shell, in words for the person; null
  // when it would. A paste must not report success for bytes dropped here.
  inputRefusal(): string | null;
  resizePty(cols: number, rows: number): void;
  // Force a SIGWINCH on the underlying PTY at the given dims. Implemented
  // as a +1 row / restore bump because the Linux kernel suppresses winsize
  // ioctls that don't actually change the size. Used to make alt-screen
  // TUIs repaint from scratch after they were dormant.
  kickPty(cols: number, rows: number): void;
};

export type Slot = {
  readonly id: number;
  readonly term: Terminal;
  readonly fitAddon: FitAddon;
  readonly searchAddon: SearchAddon;
  readonly serializeAddon: SerializeAddon;
  readonly host: HTMLDivElement;
  webglAddon: WebglAddon | null;
  webglCanvases: HTMLCanvasElement[];
  currentLeafId: number | null;
  // Leaf whose buffer this slot still holds intact after release; serialized
  // only if another leaf steals the slot.
  retainedLeafId: number | null;
  // False when something else owns the grid dimensions (a mirrored desktop
  // session). Fitting such a grid to this container narrows it, and xterm
  // disables reflow on the alternate screen, so the cells past the new width
  // are deleted rather than rewrapped: the content is gone, not hidden.
  ownsSize: boolean;
  // Writes xterm has queued and not yet parsed. A grid holding any is never
  // given to another leaf: what is queued would draw on that leaf's screen,
  // and the queries in it would be answered into that leaf's shell.
  unparsed: number;
  parked: boolean;
  oscDisposers: (() => void)[];
  observer: ResizeObserver | null;
  fitTimer: ReturnType<typeof setTimeout> | null;
  ptyTimer: ReturnType<typeof setTimeout> | null;
  webglReapTimer: ReturnType<typeof setTimeout> | null;
  slotReapTimer: ReturnType<typeof setTimeout> | null;
  unhideRaf: number | null;
  lastCols: number;
  lastRows: number;
  lastW: number;
  lastH: number;
  lastUsedAt: number;
};

const slots: Slot[] = [];
let recyclerEl: HTMLDivElement | null = null;
let adapter: SlotAdapter | null = null;

let windowActive =
  typeof document === "undefined" || (!document.hidden && document.hasFocus());
let windowActivityBound = false;
let cursorBlinkEnabled = false;

function bindWindowActivityListeners(): void {
  if (windowActivityBound || typeof window === "undefined") return;
  windowActivityBound = true;
  const sync = () => setWindowActive(!document.hidden && document.hasFocus());
  window.addEventListener("focus", sync);
  window.addEventListener("blur", sync);
  document.addEventListener("visibilitychange", sync);
}

function setWindowActive(active: boolean): void {
  if (windowActive === active) return;
  windowActive = active;
  for (const slot of slots) {
    if (slot.currentLeafId === null) continue;
    applyCursorBlinkOnSlot(
      slot,
      adapter?.isLeafFocused(slot.currentLeafId) ?? false,
    );
  }
}

export function configureRendererPool(a: SlotAdapter): void {
  adapter = a;
  bindWindowActivityListeners();
  bindTerminalFont();
}

let terminalFontBound = false;
let lastTerminalFont: string | null = null;

/** The terminal's font on this build, after the override rule, as xterm takes it. */
function terminalFontNow(
  prefs: ReturnType<typeof usePreferencesStore.getState>,
): TerminalFont {
  const font = terminalFont(prefs, isPhoneBuild());
  const stack = resolveFontFamily(font.family);
  return {
    ...font,
    family: terminalStack(stack, font.weight, font.boldWeight),
  };
}

/**
 * Brings every slot to the font now. Only a change to the font itself: a
 * mirrored grid's font is the fit's, and an unrelated setting must not put it
 * back to the reader's.
 */
function syncTerminalFont(): void {
  const font = terminalFontNow(usePreferencesStore.getState());
  const key = JSON.stringify(font);
  if (key === lastTerminalFont) return;
  lastTerminalFont = key;
  applyTerminalFont(font);
}

/**
 * Registers the installed face the terminal font names, then brings every
 * slot onto it. The phone mirrors a desktop and has no installed faces.
 */
export async function ensureTerminalFace(): Promise<void> {
  if (isPhoneBuild()) return;
  const font = terminalFont(usePreferencesStore.getState(), false);
  await loadTerminalFace(
    resolveFontFamily(font.family),
    font.weight,
    font.boldWeight,
  );
  syncTerminalFont();
}

/**
 * Every slot follows the settings from here, not from a mounted pane: a slot
 * whose pane is gone, retained or parked, would otherwise keep the old font
 * until a pane for it mounted again.
 */
function bindTerminalFont(): void {
  if (terminalFontBound) return;
  terminalFontBound = true;
  lastTerminalFont = JSON.stringify(
    terminalFontNow(usePreferencesStore.getState()),
  );
  usePreferencesStore.subscribe(() => {
    syncTerminalFont();
    void ensureTerminalFace();
  });
  void ensureTerminalFace();
}

export function forEachSlot(fn: (slot: Slot) => void): void {
  for (const s of slots) fn(s);
}

export function poolSize(): number {
  return slots.length;
}

export type PoolSlotStat = {
  id: number;
  leafId: number | null;
  retainedLeafId: number | null;
  parked: boolean;
  cols: number;
  rows: number;
  bufferLines: number;
  webgl: boolean;
  canvases: number;
};

export function poolSlotStats(): PoolSlotStat[] {
  return slots.map((s) => ({
    id: s.id,
    leafId: s.currentLeafId,
    retainedLeafId: s.retainedLeafId,
    parked: s.parked,
    cols: s.term.cols,
    rows: s.term.rows,
    bufferLines: s.term.buffer.active.length,
    webgl: !!s.webglAddon,
    canvases: s.webglCanvases.length,
  }));
}

export type PasteOutcome =
  | { reached: true }
  | { reached: false; reason: string };

// Bracketed paste via xterm, so an app that enabled it (Claude Code) treats a
// dropped path as a real paste while a plain shell gets the literal text.
// xterm discards a paste while stdin is disabled and the bridge drops typing
// it cannot deliver, both silently, so either is reported rather than pasted.
export function pasteIntoLeaf(leafId: number, text: string): PasteOutcome {
  const slot = slots.find((s) => s.currentLeafId === leafId);
  if (!slot) return { reached: false, reason: "it is not open" };
  const bridge = adapter?.resolveLeaf(leafId);
  const reason = bridge
    ? (bridge.inputRefusal() ??
      (slot.term.options.disableStdin ? "it is not accepting typing" : null))
    : "it has no shell";
  if (reason !== null) return { reached: false, reason };
  slot.term.paste(text);
  return { reached: true };
}

function getRecycler(): HTMLDivElement {
  if (recyclerEl?.isConnected) return recyclerEl;
  const el = document.createElement("div");
  el.setAttribute("data-hylla-recycler", "");
  el.style.cssText =
    "position:fixed;left:-99999px;top:-99999px;width:1024px;height:768px;overflow:hidden;pointer-events:none;contain:strict;";
  document.body.appendChild(el);
  recyclerEl = el;
  return el;
}

const MCR_BG_ACTIVE = 4.5;
const MCR_BG_INACTIVE = 1;

function bgActive(
  prefs: ReturnType<typeof usePreferencesStore.getState>,
): boolean {
  return prefs.backgroundKind === "image" && !!prefs.backgroundImageId;
}

function termOptions() {
  const prefs = usePreferencesStore.getState();
  const font = terminalFontNow(prefs);
  return {
    fontFamily: font.family,
    fontWeight: font.weight as FontWeight,
    fontWeightBold: font.boldWeight as FontWeight,
    letterSpacing: font.letterSpacing,
    // Page zoom scales the terminal with the rest of the window.
    fontSize: font.size,
    theme: buildTerminalTheme(),
    cursorBlink: false,
    cursorStyle: "bar" as const,
    cursorInactiveStyle: "outline" as const,
    scrollback: prefs.terminalScrollback,
    allowProposedApi: true,
    minimumContrastRatio: bgActive(prefs) ? MCR_BG_ACTIVE : MCR_BG_INACTIVE,
    // A program that asked for the mouse (Claude Code does) gets every drag,
    // so a drag selects nothing. Elsewhere Shift-drag selects anyway; on a
    // Mac xterm reads only Option, and only with this on.
    macOptionClickForcesSelection: true,
  };
}

export function applyBackgroundActive(active: boolean): void {
  const value = active ? MCR_BG_ACTIVE : MCR_BG_INACTIVE;
  for (const slot of slots) {
    if (slot.term.options.minimumContrastRatio === value) continue;
    slot.term.options.minimumContrastRatio = value;
  }
}

function createSlot(): Slot {
  const term = new Terminal(termOptions());
  const fitAddon = new FitAddon();
  const searchAddon = new SearchAddon();
  const serializeAddon = new SerializeAddon();
  term.loadAddon(fitAddon);
  term.loadAddon(searchAddon);
  term.loadAddon(serializeAddon);
  term.loadAddon(
    new WebLinksAddon((_e, uri) => openUrl(uri).catch(console.error)),
  );

  const host = document.createElement("div");
  host.style.cssText = "width:100%;height:100%;";
  host.setAttribute("data-hylla-slot", String(slots.length));
  getRecycler().appendChild(host);
  term.open(host);
  // xterm moves the row shown when the grid's rows change, as a phone turning
  // does, but keeps the history's scroll offset where the old row was: the
  // first drag back after it moved by the rows the grid gained or lost too.
  term.onResize(() => resyncScrollArea(term));
  installDomCharMeasure(term);
  // Disposed with the terminal, as every addon is. Only the old way of
  // selecting by touch needs it (`touchSelectionSwitch.ts`).
  if (isPhoneBuild() && !APP_DRAWS_TOUCH_SELECTION) {
    term.loadAddon(new TextLayerAddon());
  }

  const slot: Slot = {
    id: slots.length,
    term,
    fitAddon,
    searchAddon,
    serializeAddon,
    host,
    webglAddon: null,
    webglCanvases: [],
    currentLeafId: null,
    retainedLeafId: null,
    ownsSize: true,
    unparsed: 0,
    parked: false,
    oscDisposers: [],
    observer: null,
    fitTimer: null,
    ptyTimer: null,
    webglReapTimer: null,
    slotReapTimer: null,
    unhideRaf: null,
    lastCols: term.cols,
    lastRows: term.rows,
    lastW: 0,
    lastH: 0,
    lastUsedAt: 0,
  };

  // Counted at the grid itself, so no writer can miss it: xterm has no way to
  // ask what it has yet to parse.
  term.write = (data, callback) => {
    slot.unparsed++;
    Terminal.prototype.write.call(term, data, () => {
      slot.unparsed--;
      if (slot.unparsed === 0) settlePoolSize();
      callback?.();
    });
  };

  term.attachCustomKeyEventHandler((event) => {
    // During IME composition the browser is assembling a multi-keystroke
    // character (Chinese pinyin → hanzi, Korean jamo → syllable, etc.).
    // Raw keydown events — including the Enter that commits a candidate —
    // must NOT be forwarded to the PTY; xterm will receive the final
    // composed string through its own compositionend handler instead.
    // keyCode 229 ("Process") is what Chromium reports for every key
    // pressed inside an active IME session when isComposing is not yet set.
    if (event.isComposing || event.keyCode === 229) return false;

    const leafId = slot.currentLeafId;
    if (leafId === null) return false;
    const bridge = adapter?.resolveLeaf(leafId);
    if (!bridge) return true;
    // The phone build only: a desktop keyboard keeps xterm's own handling.
    if (isPhoneBuild() && endTouchSelectionOnEscape(term, event)) return false;
    if (isPhoneBuild() && takePhoneKey(term, event)) return false;
    const rewrite = terminalShellRewrite(event, {
      isMac: IS_MAC,
      altScreen: isAltScreen(slot),
    });
    if (rewrite) {
      event.preventDefault();
      if (event.type === "keydown") bridge.writeToPty(rewrite);
      return false;
    }
    if (isShiftEnter(event)) {
      event.preventDefault();
      if (event.type === "keydown") bridge.writeToPty("\x1b\r");
      return false;
    }
    // The phone's hardware Cmd+C; the desktop's stays WebKit's Copy.
    if (isPhoneBuild() && copyOnPhoneKey(term, event)) return false;
    if (isTerminalCopy(event)) {
      if (event.type === "keydown" && slot.term.hasSelection()) {
        const sel = slot.term.getSelection();
        if (sel) void writeTerminalClipboard(sel);
      }
      event.preventDefault();
      return false;
    }
    if (isTerminalPaste(event)) {
      if (event.type === "keydown") {
        const targetLeafId = slot.currentLeafId;
        // An empty paste is still sent: with an image on the clipboard it is
        // what tells a program such as Claude Code to fetch the image itself.
        void readTerminalClipboard().then((text) => {
          if (text !== null && slot.currentLeafId === targetLeafId)
            slot.term.paste(text);
        });
      }
      event.preventDefault();
      return false;
    }
    return true;
  });

  term.onData((data) => {
    const leafId = slot.currentLeafId;
    if (leafId === null) return;
    adapter?.resolveLeaf(leafId)?.writeToPty(data);
  });

  slots.push(slot);
  return slot;
}

type PickResult = { slot: Slot; previousLeafId: number | null };

function isAltScreen(s: Slot): boolean {
  try {
    return s.term.buffer.active.type === "alternate";
  } catch {
    return false;
  }
}

function evictionScore(s: Slot): number {
  const leafId = s.currentLeafId;
  const visible = leafId !== null && (adapter?.isLeafVisible(leafId) ?? false);
  const busy = leafId !== null && (adapter?.isLeafBusy(leafId) ?? false);
  const blocks = leafId !== null && (adapter?.isLeafBlocks(leafId) ?? false);
  const focused = leafId !== null && (adapter?.isLeafFocused(leafId) ?? false);
  return (
    (visible ? 1000 : 0) +
    (isAltScreen(s) ? 100 : 0) +
    (busy ? 80 : 0) +
    (blocks ? 50 : 0) +
    (focused ? 10 : 0) +
    s.lastUsedAt / 1e12
  );
}

function pickSlotFor(leafId: number): PickResult {
  const retainedOwn = slots.find(
    (s) => s.currentLeafId === null && s.retainedLeafId === leafId,
  );
  if (retainedOwn) return { slot: retainedOwn, previousLeafId: null };

  const clean = slots.find(
    (s) => s.currentLeafId === null && s.retainedLeafId === null,
  );
  if (clean) return { slot: clean, previousLeafId: null };
  if (slots.length < POOL_MAX_SIZE)
    return { slot: createSlot(), previousLeafId: null };

  // Retained buffers are cheaper to lose than bound ones: serialize, no evict.
  let retained: Slot | null = null;
  for (const s of slots) {
    if (s.currentLeafId !== null) continue;
    if (!retained || s.lastUsedAt < retained.lastUsedAt) retained = s;
  }
  if (retained) return { slot: retained, previousLeafId: null };

  let best: Slot | null = null;
  let bestScore = Number.POSITIVE_INFINITY;
  for (const s of slots) {
    if (s.currentLeafId === leafId) return { slot: s, previousLeafId: null };
    const score = evictionScore(s);
    if (score < bestScore) {
      bestScore = score;
      best = s;
    }
  }
  const chosen = best ?? slots[0];
  if (chosen === undefined) {
    throw new Error("renderer pool is full but contains no slots");
  }
  return { slot: chosen, previousLeafId: chosen.currentLeafId };
}

export type AcquireParams = {
  leafId: number;
  container: HTMLDivElement;
  snapshot: string | null;
  // True if the slot was in alt-screen mode (TUI like vim, htop, dofek)
  // at the time it was released. When set, bindSlot skips ring replay
  // and kicks SIGWINCH so the TUI repaints from scratch.
  altScreen: boolean;
  /**
   * `term` is the grid the drained bytes are parsed in, which a replay may
   * resize while it parses; absent when they are dropped unparsed.
   */
  drainRing: (write: (bytes: Uint8Array) => void, term?: Terminal) => void;
  shellExited: boolean;
  searchQuery: string | null;
  cols: number;
  rows: number;
  // False for a leaf whose size belongs elsewhere (a mirrored desktop session):
  // the pool then renders into the given grid and never resizes it.
  ownsSize: boolean;
  registerOsc: (term: Terminal) => (() => void)[];
  onSearchReady: (addon: SearchAddon) => void;
};

export function acquireSlot(params: AcquireParams): Slot {
  const existing = slots.find((s) => s.currentLeafId === params.leafId);
  if (existing) {
    rewireSlot(existing, params);
    return existing;
  }

  let pick = pickSlotFor(params.leafId);
  if (
    pick.slot.unparsed > 0 &&
    pick.slot.retainedLeafId !== params.leafId &&
    pick.slot.currentLeafId !== params.leafId
  ) {
    // Its owner's output is still queued in it. The pool runs over its size
    // until that output is parsed, then shrinks back.
    pick = { slot: createSlot(), previousLeafId: null };
  }
  if (pick.previousLeafId !== null) {
    adapter?.evictLeaf(pick.previousLeafId);
  }
  if (
    pick.slot.currentLeafId !== null &&
    pick.slot.currentLeafId !== params.leafId
  ) {
    detachSlotFromLeaf(pick.slot, false);
  }
  if (
    pick.slot.retainedLeafId !== null &&
    pick.slot.retainedLeafId !== params.leafId
  ) {
    adapter?.storeSnapshot(pick.slot.retainedLeafId, serializeSlot(pick.slot));
    discardRetention(pick.slot);
  }
  bindSlot(pick.slot, params);
  return pick.slot;
}

function discardRetention(slot: Slot): void {
  slot.retainedLeafId = null;
  for (const d of slot.oscDisposers) {
    try {
      d();
    } catch {}
  }
  slot.oscDisposers = [];
}

function bindSlot(slot: Slot, p: AcquireParams): void {
  const fast = slot.retainedLeafId === p.leafId;
  const stale =
    !slot.webglAddon ||
    slot.parked ||
    performance.now() - slot.lastUsedAt > SLOT_STALE_MS;
  const hadWebgl = !!slot.webglAddon;
  slot.retainedLeafId = null;
  slot.currentLeafId = p.leafId;
  slot.ownsSize = p.ownsSize;
  slot.lastUsedAt = performance.now();

  cancelPendingUnhide(slot);
  cancelWebglReap(slot);
  cancelSlotReap(slot);
  unparkSlotHost(slot);
  if (!fast) {
    slot.host.style.visibility = "hidden";
    if (hadWebgl) disposeSlotWebgl(slot);
  }

  if (slot.host.parentNode !== p.container) {
    p.container.appendChild(slot.host);
  }

  slot.term.options.disableStdin = p.shellExited;

  if (!fast) {
    slot.term.clear();
    slot.term.reset();

    if (
      p.cols > 0 &&
      p.rows > 0 &&
      (slot.term.cols !== p.cols || slot.term.rows !== p.rows)
    ) {
      slot.term.resize(p.cols, p.rows);
    }

    if (p.snapshot) {
      try {
        slot.term.write(p.snapshot);
      } catch (e) {
        console.warn("[hylla] snapshot replay failed:", e);
      }
    }
    if (p.altScreen && p.ownsSize) {
      // TUI output is incremental cursor-positioned updates that can't be
      // replayed on top of a stale snapshot; the SIGWINCH kick below makes
      // the TUI redraw from scratch instead.
      p.drainRing(() => {});
    } else {
      // A leaf that does not own its size cannot kick the program into a
      // redraw, so what arrived while it had no slot is all it will ever get:
      // dropped, the screen stays as it was when the slot was taken, for as
      // long as the program has nothing new to say about each cell.
      p.drainRing((bytes) => slot.term.write(bytes), slot.term);
    }
    try {
      slot.term.write("\x1b[?25h");
    } catch {}

    for (const d of slot.oscDisposers) {
      try {
        d();
      } catch {}
    }
    slot.oscDisposers = p.registerOsc(slot.term);
  } else {
    p.drainRing((bytes) => slot.term.write(bytes), slot.term);
  }

  setupResizeObserver(slot, p);
  if (slot.ownsSize) slot.fitAddon.fit();
  slot.lastCols = slot.term.cols;
  slot.lastRows = slot.term.rows;
  slot.lastW = p.container.clientWidth;
  slot.lastH = p.container.clientHeight;
  if (slot.ownsSize && (slot.lastCols !== p.cols || slot.lastRows !== p.rows)) {
    // resizePty updates session.cols/rows + pty backend; no separate scope call.
    adapter?.resolveLeaf(p.leafId)?.resizePty(slot.lastCols, slot.lastRows);
  }

  if (!fast && p.searchQuery) {
    try {
      slot.searchAddon.findNext(p.searchQuery);
    } catch {}
  }

  applyCursorBlinkOnSlot(slot, adapter?.isLeafFocused(p.leafId) ?? false);

  if (!fast && p.altScreen && p.ownsSize && !p.shellExited) {
    adapter?.resolveLeaf(p.leafId)?.kickPty(slot.term.cols, slot.term.rows);
  }

  if (fast) {
    if (stale) {
      if (!slot.webglAddon) attachWebgl(slot);
      try {
        slot.term.refresh(0, slot.term.rows - 1);
      } catch {}
    }
    if (focusesOnShow() && adapter?.isLeafFocused(p.leafId)) slot.term.focus();
  } else {
    scheduleUnhide(slot, stale || hadWebgl);
  }

  p.onSearchReady(slot.searchAddon);
  for (const fn of [...(slotListeners.get(p.leafId) ?? [])]) fn();
}

const slotListeners = new Map<number, Set<() => void>>();

/**
 * Hears each time `leafId` is given a grid. A pane mounts before its session
 * binds one, and a stolen slot comes back as another terminal, so whatever
 * watches a leaf's terminal looks again here; returns the unsubscribe.
 */
export function onLeafSlot(leafId: number, fn: () => void): () => void {
  let set = slotListeners.get(leafId);
  if (!set) {
    set = new Set();
    slotListeners.set(leafId, set);
  }
  set.add(fn);
  return () => {
    set.delete(fn);
    if (set.size === 0) slotListeners.delete(leafId);
  };
}

function scheduleUnhide(slot: Slot, stale: boolean): void {
  slot.unhideRaf = requestAnimationFrame(() => {
    slot.unhideRaf = requestAnimationFrame(() => {
      slot.unhideRaf = null;
      slot.host.style.visibility = "";
      if (stale) {
        if (!slot.webglAddon) attachWebgl(slot);
        try {
          slot.term.refresh(0, slot.term.rows - 1);
        } catch {}
      }
      const leafId = slot.currentLeafId;
      if (
        focusesOnShow() &&
        leafId !== null &&
        adapter?.isLeafFocused(leafId)
      ) {
        slot.term.focus();
      }
    });
  });
}

function cancelPendingUnhide(slot: Slot): void {
  if (slot.unhideRaf !== null) {
    cancelAnimationFrame(slot.unhideRaf);
    slot.unhideRaf = null;
  }
}

function rewireSlot(slot: Slot, p: AcquireParams): void {
  slot.lastUsedAt = performance.now();
  slot.ownsSize = p.ownsSize;
  unparkSlotHost(slot);
  if (slot.host.parentNode !== p.container) {
    p.container.appendChild(slot.host);
  }
  setupResizeObserver(slot, p);
  if (slot.ownsSize) slot.fitAddon.fit();
  slot.lastW = p.container.clientWidth;
  slot.lastH = p.container.clientHeight;
  if (
    slot.ownsSize &&
    (slot.term.cols !== p.cols || slot.term.rows !== p.rows)
  ) {
    adapter?.resolveLeaf(p.leafId)?.resizePty(slot.term.cols, slot.term.rows);
  }
  slot.lastCols = slot.term.cols;
  slot.lastRows = slot.term.rows;
  p.onSearchReady(slot.searchAddon);
}

function setupResizeObserver(slot: Slot, p: AcquireParams): void {
  slot.observer?.disconnect();
  if (slot.fitTimer) clearTimeout(slot.fitTimer);
  if (slot.ptyTimer) clearTimeout(slot.ptyTimer);
  slot.fitTimer = null;
  slot.ptyTimer = null;

  const container = p.container;
  const flushPty = () => {
    slot.ptyTimer = null;
    if (slot.currentLeafId !== p.leafId) return;
    if (slot.term.cols === slot.lastCols && slot.term.rows === slot.lastRows)
      return;
    slot.lastCols = slot.term.cols;
    slot.lastRows = slot.term.rows;
    adapter?.resolveLeaf(p.leafId)?.resizePty(slot.lastCols, slot.lastRows);
  };

  slot.observer = new ResizeObserver(() => {
    if (slot.parked || !slot.ownsSize) return;
    if (slot.fitTimer) clearTimeout(slot.fitTimer);
    slot.fitTimer = setTimeout(() => {
      slot.fitTimer = null;
      if (slot.currentLeafId !== p.leafId || slot.parked) return;
      const w = container.clientWidth;
      const h = container.clientHeight;
      if (w === slot.lastW && h === slot.lastH) return;
      slot.lastW = w;
      slot.lastH = h;
      slot.fitAddon.fit();
      if (slot.ptyTimer) clearTimeout(slot.ptyTimer);
      slot.ptyTimer = setTimeout(flushPty, PTY_RESIZE_DEBOUNCE_MS);
    }, FIT_DEBOUNCE_MS);
  });
  slot.observer.observe(container);
}

export type SerializeOutput = {
  snapshot: string | null;
  cols: number;
  rows: number;
  altScreen: boolean;
};

export type ReleaseOutput = { cols: number; rows: number };

export function releaseSlot(leafId: number): ReleaseOutput | null {
  const slot = slots.find((s) => s.currentLeafId === leafId);
  if (!slot) return null;
  detachSlotFromLeaf(slot, true);
  return { cols: slot.term.cols, rows: slot.term.rows };
}

function serializeSlot(slot: Slot): SerializeOutput {
  let snapshot: string | null = null;
  try {
    const cap = Math.min(
      SNAPSHOT_SCROLLBACK_CAP,
      usePreferencesStore.getState().terminalScrollback,
    );
    snapshot = slot.serializeAddon.serialize({ scrollback: cap });
  } catch (e) {
    console.warn("[hylla] serialize failed:", e);
  }
  return {
    snapshot,
    cols: slot.term.cols,
    rows: slot.term.rows,
    altScreen: isAltScreen(slot),
  };
}

function detachSlotFromLeaf(slot: Slot, retain: boolean): void {
  if (retain && slot.currentLeafId !== null) {
    slot.retainedLeafId = slot.currentLeafId;
    parkSlotHost(slot);
  } else {
    discardRetention(slot);
    unparkSlotHost(slot);
    if (slot.host.parentNode !== getRecycler()) {
      getRecycler().appendChild(slot.host);
    }
  }

  slot.observer?.disconnect();
  slot.observer = null;
  if (slot.fitTimer) clearTimeout(slot.fitTimer);
  if (slot.ptyTimer) clearTimeout(slot.ptyTimer);
  slot.fitTimer = null;
  slot.ptyTimer = null;

  cancelPendingUnhide(slot);
  slot.host.style.visibility = "";

  slot.currentLeafId = null;
  slot.lastUsedAt = performance.now();
  scheduleWebglReap(slot);
  scheduleSlotReap(slot);
}

// display:none makes xterm's IntersectionObserver pause rendering while the
// buffer keeps parsing writes; visibility:hidden would not (geometry remains).
function parkSlotHost(slot: Slot): void {
  if (slot.parked) return;
  slot.parked = true;
  slot.host.style.display = "none";
}

function unparkSlotHost(slot: Slot): void {
  if (!slot.parked) return;
  slot.parked = false;
  slot.host.style.display = "";
}

function scheduleWebglReap(slot: Slot): void {
  cancelWebglReap(slot);
  if (!slot.webglAddon) return;
  slot.webglReapTimer = setTimeout(() => {
    slot.webglReapTimer = null;
    if (slot.currentLeafId === null || slot.parked) disposeSlotWebgl(slot);
  }, WEBGL_REAP_GRACE_MS);
}

function cancelWebglReap(slot: Slot): void {
  if (slot.webglReapTimer !== null) {
    clearTimeout(slot.webglReapTimer);
    slot.webglReapTimer = null;
  }
}

function scheduleSlotReap(slot: Slot): void {
  cancelSlotReap(slot);
  slot.slotReapTimer = setTimeout(() => {
    slot.slotReapTimer = null;
    reapIdleSlot(slot);
  }, SLOT_REAP_GRACE_MS);
}

function cancelSlotReap(slot: Slot): void {
  if (slot.slotReapTimer !== null) {
    clearTimeout(slot.slotReapTimer);
    slot.slotReapTimer = null;
  }
}

function reapIdleSlot(slot: Slot): void {
  if (slot.currentLeafId !== null) return;
  const idle = slots.filter((s) => s.currentLeafId === null);
  if (idle.length <= IDLE_SLOTS_KEEP_WARM) return;
  idle.sort((a, b) => a.lastUsedAt - b.lastUsedAt);
  const surplus = idle.slice(0, idle.length - IDLE_SLOTS_KEEP_WARM);
  if (!surplus.includes(slot)) return;
  if (slot.retainedLeafId !== null) {
    adapter?.storeSnapshot(slot.retainedLeafId, serializeSlot(slot));
  }
  disposeSlot(slot);
}

let shrinkQueued = false;

/**
 * Brings a pool that went over its size back to it, once a grid has parsed
 * what was queued in it. After xterm's parse loop, never inside it: the grid
 * given up may be the one it is parsing.
 */
function settlePoolSize(): void {
  if (shrinkQueued || slots.length <= POOL_MAX_SIZE) return;
  shrinkQueued = true;
  queueMicrotask(() => {
    shrinkQueued = false;
    shrinkPool();
  });
}

/** The grid the pool takes next, in the order `pickSlotFor` takes one. */
function nextToGiveUp(): Slot | null {
  const idle = slots.filter((s) => s.currentLeafId === null);
  const clean = idle.find((s) => s.retainedLeafId === null);
  if (clean) return clean;
  let pick: Slot | null = null;
  for (const s of idle) {
    if (!pick || s.lastUsedAt < pick.lastUsedAt) pick = s;
  }
  if (pick) return pick;
  let bestScore = Number.POSITIVE_INFINITY;
  for (const s of slots) {
    const score = evictionScore(s);
    if (score < bestScore) {
      bestScore = score;
      pick = s;
    }
  }
  return pick;
}

/**
 * Gives up grids until the pool is at its size. One still parsing is waited
 * for, never passed over for one on screen: its own finish asks again.
 */
function shrinkPool(): void {
  while (slots.length > POOL_MAX_SIZE) {
    const victim = nextToGiveUp();
    if (!victim || victim.unparsed > 0) return;
    if (victim.currentLeafId !== null) {
      adapter?.evictLeaf(victim.currentLeafId);
      if (victim.currentLeafId !== null) detachSlotFromLeaf(victim, true);
    }
    if (victim.retainedLeafId !== null) {
      adapter?.storeSnapshot(victim.retainedLeafId, serializeSlot(victim));
    }
    disposeSlot(victim);
  }
}

function disposeSlot(slot: Slot): void {
  cancelSlotReap(slot);
  cancelWebglReap(slot);
  cancelPendingUnhide(slot);
  if (slot.fitTimer) clearTimeout(slot.fitTimer);
  if (slot.ptyTimer) clearTimeout(slot.ptyTimer);
  slot.fitTimer = null;
  slot.ptyTimer = null;
  slot.observer?.disconnect();
  slot.observer = null;
  for (const d of slot.oscDisposers) {
    try {
      d();
    } catch {}
  }
  slot.oscDisposers = [];
  disposeSlotWebgl(slot);
  try {
    slot.term.dispose();
  } catch (e) {
    console.warn("[hylla] slot dispose failed:", e);
  }
  slot.host.remove();
  const i = slots.indexOf(slot);
  if (i >= 0) slots.splice(i, 1);
}

const WEBGL_RECOVERY_DELAY_MS = 250;
// Below this a re-shown slot is fresh enough to trust; above it, repaint on
// unhide to defeat silent GPU/context staleness.
const SLOT_STALE_MS = 10_000;
const WEBGL_REAP_GRACE_MS = 30_000;
const SLOT_REAP_GRACE_MS = 45_000;
const IDLE_SLOTS_KEEP_WARM = 1;

function attachWebgl(slot: Slot): void {
  if (slot.webglAddon || !slot.term.element) return;
  if (!usePreferencesStore.getState().terminalWebglEnabled) return;
  const elem = slot.term.element;
  const before = new Set<HTMLCanvasElement>(
    elem.querySelectorAll<HTMLCanvasElement>("canvas"),
  );
  try {
    const webgl = new WebglAddon();
    webgl.onContextLoss(() => {
      const cur = slot.webglAddon;
      if (cur === webgl) {
        slot.webglAddon = null;
        slot.webglCanvases = [];
      }
      try {
        webgl.dispose();
      } catch {}
      // Recovery: WebKit may transiently lose contexts on sleep/wake or GPU
      // reset; without re-attach the slot would silently fall back to DOM
      // forever. Defer past WebKit's reset window before retrying.
      setTimeout(() => {
        if (slot.webglAddon || slot.currentLeafId === null || slot.parked)
          return;
        if (!usePreferencesStore.getState().terminalWebglEnabled) return;
        attachWebgl(slot);
        if (slot.webglAddon) {
          try {
            slot.term.refresh(0, slot.term.rows - 1);
          } catch {}
        }
      }, WEBGL_RECOVERY_DELAY_MS);
    });
    slot.term.loadAddon(webgl);
    const after = elem.querySelectorAll<HTMLCanvasElement>("canvas");
    const added: HTMLCanvasElement[] = [];
    for (const c of after) if (!before.has(c)) added.push(c);
    slot.webglAddon = webgl;
    slot.webglCanvases = added;
  } catch (e) {
    console.warn("[hylla-webgl] unavailable:", e);
  }
}

function disposeSlotWebgl(slot: Slot): void {
  if (!slot.webglAddon) return;
  const addon = slot.webglAddon;
  for (const canvas of slot.webglCanvases) releaseCanvasContext(canvas);
  slot.webglCanvases = [];
  try {
    addon.dispose();
  } catch (e) {
    console.warn("[hylla-webgl] dispose failed:", e);
  }
  try {
    const r = (
      addon as unknown as { _renderer?: Record<string, unknown> | null }
    )._renderer;
    if (r) {
      r._canvas = null;
      r._gl = null;
      r._charAtlas = null;
      r._atlas = null;
    }
    (
      addon as unknown as { _renderer?: unknown; _renderService?: unknown }
    )._renderer = null;
    (
      addon as unknown as { _renderer?: unknown; _renderService?: unknown }
    )._renderService = null;
  } catch {}
  slot.webglAddon = null;
}

function releaseCanvasContext(canvas: HTMLCanvasElement): void {
  let gl: WebGL2RenderingContext | WebGLRenderingContext | null = null;
  try {
    gl = canvas.getContext("webgl2") as WebGL2RenderingContext | null;
  } catch {}
  if (!gl) {
    try {
      gl = canvas.getContext("webgl") as WebGLRenderingContext | null;
    } catch {}
  }
  if (gl) {
    try {
      const ext = gl.getExtension("WEBGL_lose_context");
      if (ext && !gl.isContextLost()) ext.loseContext();
    } catch {}
  }
  try {
    canvas.width = 0;
    canvas.height = 0;
  } catch {}
}

export function applyWebglPreference(enabled: boolean): void {
  for (const slot of slots) {
    if (enabled) {
      if (slot.currentLeafId !== null && !slot.parked && !slot.webglAddon) {
        attachWebgl(slot);
        if (slot.webglAddon) {
          try {
            slot.term.refresh(0, slot.term.rows - 1);
          } catch {}
        }
      }
    } else if (slot.webglAddon) {
      cancelWebglReap(slot);
      disposeSlotWebgl(slot);
    }
  }
}

// Parked and retained slots can't be measured (display:none); poison lastW
// so the refit happens on unpark/rebind instead.
function refitSlot(slot: Slot): void {
  if (slot.parked || slot.currentLeafId === null) {
    slot.lastW = -1;
    return;
  }
  // A smaller font on a mirrored grid is how more of the desktop's columns fit
  // on the phone; refitting would instead throw the columns away.
  if (!slot.ownsSize) return;
  slot.fitAddon.fit();
  slot.lastCols = slot.term.cols;
  slot.lastRows = slot.term.rows;
  adapter
    ?.resolveLeaf(slot.currentLeafId)
    ?.resizePty(slot.term.cols, slot.term.rows);
}

/**
 * One font change to every slot, shown or pooled: size, face, weight and
 * spacing land together, and a slot whose cells moved is refit once.
 */
export function applyTerminalFont(font: TerminalFont): void {
  for (const slot of slots) {
    const o = slot.term.options;
    const cells =
      o.fontSize !== font.size ||
      o.fontFamily !== font.family ||
      o.letterSpacing !== font.letterSpacing;
    if (o.fontSize !== font.size) o.fontSize = font.size;
    if (o.fontFamily !== font.family) o.fontFamily = font.family;
    if (o.letterSpacing !== font.letterSpacing) {
      o.letterSpacing = font.letterSpacing;
    }
    if (o.fontWeight !== font.weight) o.fontWeight = font.weight as FontWeight;
    if (o.fontWeightBold !== font.boldWeight) {
      o.fontWeightBold = font.boldWeight as FontWeight;
    }
    if (!cells) continue;
    refitSlot(slot);
    // A fit that keeps the rows, a mirrored grid and a pooled one all leave
    // xterm no resize to re-place its history's scroll offset by.
    resyncScrollArea(slot.term);
  }
}

export function applyScrollback(value: number): void {
  for (const slot of slots) {
    if (slot.term.options.scrollback === value) continue;
    slot.term.options.scrollback = value;
  }
}

export function applyTheme(): void {
  const theme = buildTerminalTheme();
  for (const slot of slots) {
    slot.term.options.theme = theme;
  }
}

export function focusSlot(leafId: number): void {
  const slot = slots.find((s) => s.currentLeafId === leafId);
  slot?.term.focus();
}

/**
 * Whether a terminal coming on screen takes focus by itself. On the phone,
 * focus raises the keyboard, which covers half the screen and the tab bar
 * with it, so a terminal reached by navigation waits for a tap into it, as
 * iOS's own apps do. On the desktop focus is free and typing starts at once.
 */
export function focusesOnShow(): boolean {
  return !isPhoneBuild();
}

/** Focuses a terminal that has just come on screen, where that is wanted. */
export function focusSlotOnShow(leafId: number): void {
  if (focusesOnShow()) focusSlot(leafId);
}

export function setSlotFocused(leafId: number, focused: boolean): void {
  const slot = slots.find((s) => s.currentLeafId === leafId);
  if (!slot) return;
  applyCursorBlinkOnSlot(slot, focused);
}

export function applyCursorBlink(enabled: boolean): void {
  cursorBlinkEnabled = enabled;
  for (const slot of slots) {
    if (slot.currentLeafId === null) continue;
    applyCursorBlinkOnSlot(
      slot,
      adapter?.isLeafFocused(slot.currentLeafId) ?? false,
    );
  }
}

function applyCursorBlinkOnSlot(slot: Slot, focused: boolean): void {
  const desired = shouldCursorBlink(cursorBlinkEnabled, windowActive, focused);
  if (slot.term.options.cursorBlink === desired) return;
  slot.term.options.cursorBlink = desired;
}

export function getSlotForLeaf(leafId: number): Slot | null {
  return slots.find((s) => s.currentLeafId === leafId) ?? null;
}

export function isLeafAltScreen(leafId: number): boolean {
  const slot = slots.find((s) => s.currentLeafId === leafId);
  return slot ? isAltScreen(slot) : false;
}

/**
 * Whether this leaf's grid decides its own size. False while another device
 * owns the terminal: one PTY, one size, so a window that may not move the PTY
 * may not move its own grid either — it would draw every line wrapped at a
 * column the shell is not using. Turning it back on refits at once, because the
 * container may have changed under the whole time it was off.
 */
export function setLeafOwnsSize(leafId: number, owns: boolean): void {
  const slot = slots.find((s) => s.currentLeafId === leafId);
  if (!slot || slot.ownsSize === owns) return;
  slot.ownsSize = owns;
  if (owns) refitSlot(slot);
}

export function parkLeafSlot(leafId: number): void {
  const slot = slots.find((s) => s.currentLeafId === leafId);
  if (!slot) return;
  parkSlotHost(slot);
  scheduleWebglReap(slot);
}

export function refreshLeafSlot(leafId: number): void {
  const slot = slots.find((s) => s.currentLeafId === leafId);
  if (!slot) return;
  cancelWebglReap(slot);
  unparkSlotHost(slot);
  if (usePreferencesStore.getState().terminalWebglEnabled && !slot.webglAddon) {
    attachWebgl(slot);
  }
  // The observer skips parked slots; catch up on container resizes here.
  const container = slot.host.parentElement;
  if (
    slot.ownsSize &&
    container &&
    (container.clientWidth !== slot.lastW ||
      container.clientHeight !== slot.lastH)
  ) {
    slot.lastW = container.clientWidth;
    slot.lastH = container.clientHeight;
    slot.fitAddon.fit();
    if (slot.term.cols !== slot.lastCols || slot.term.rows !== slot.lastRows) {
      slot.lastCols = slot.term.cols;
      slot.lastRows = slot.term.rows;
      adapter?.resolveLeaf(leafId)?.resizePty(slot.lastCols, slot.lastRows);
    }
  }
  try {
    slot.term.refresh(0, slot.term.rows - 1);
  } catch {}
}

export function disposeLeafSlot(leafId: number): void {
  const slot = slots.find(
    (s) => s.currentLeafId === leafId || s.retainedLeafId === leafId,
  );
  if (slot) disposeSlot(slot);
}

export function discardRetainedSlot(leafId: number): void {
  const slot = slots.find(
    (s) => s.currentLeafId === null && s.retainedLeafId === leafId,
  );
  if (!slot) return;
  discardRetention(slot);
  slot.term.clear();
  slot.term.reset();
}

export function getLiveSlotForLeaf(leafId: number): Slot | null {
  return (
    slots.find(
      (s) => s.currentLeafId === leafId || s.retainedLeafId === leafId,
    ) ?? null
  );
}

const IS_MAC =
  typeof navigator !== "undefined" &&
  /Mac|iPhone|iPad/.test(navigator.userAgent);

function isTerminalCopy(e: KeyboardEvent): boolean {
  return (
    !IS_MAC &&
    e.ctrlKey &&
    e.shiftKey &&
    !e.altKey &&
    !e.metaKey &&
    (e.code === "KeyC" || e.key === "c" || e.key === "C")
  );
}

/**
 * The desktop's Cmd+V reads the native clipboard here, so a paste never
 * depends on WebKit delivering a paste event of its own. The phone keeps
 * WebKit's paste: its shell has no native clipboard to read instead.
 */
function isTerminalPaste(e: KeyboardEvent): boolean {
  if (IS_MAC) {
    return (
      !isPhoneBuild() &&
      e.metaKey &&
      !e.ctrlKey &&
      !e.altKey &&
      (e.code === "KeyV" || e.key === "v" || e.key === "V")
    );
  }
  return (
    e.ctrlKey &&
    e.shiftKey &&
    !e.altKey &&
    !e.metaKey &&
    (e.code === "KeyV" || e.key === "v" || e.key === "V")
  );
}

function isShiftEnter(e: KeyboardEvent): boolean {
  return (
    e.key === "Enter" && e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey
  );
}
