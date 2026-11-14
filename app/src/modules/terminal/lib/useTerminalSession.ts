import { ensureMonoFontsLoaded } from "@/lib/fonts";
import type { ConnectionError } from "@/lib/remote/connection";
import type { CloseInfo } from "@/lib/remote/frames";
import {
  clearLinkNotice,
  onPairingEnd,
  sayLinkNotice,
} from "@/lib/remote/linkStatus";
import { isPtyGone } from "@/lib/remote/ptyGone";
import { isLinkFailure, neverSent } from "@/mobile/ipc/routes";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  type DesktopSessionInfo,
  listDesktopSessions,
  parseHeld,
  standHeldRefusal,
} from "@/modules/sidebar/lib/desktopSession";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { SearchAddon } from "@xterm/addon-search";
import type { Terminal } from "@xterm/xterm";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  BlockDecorations,
  type BlockMatch,
  type VisibleBlocks,
} from "../block/lib/blockDecorations";
import type { BlockMode } from "../block/lib/modeMachine";
import { clockMark, commandForgotten } from "./commandClock";
import { DormantRing } from "./dormantRing";
import { keptNoticeOf } from "./keptTabs";
import { applyTypedModifiers } from "./keyBar";
import { launchCommandFault } from "./launchCommand";
import {
  forgetLeafScreen,
  leafHasScreen,
  markLeafScreen,
  whenPainted,
} from "./leafScreen";
import { TYPING_NOT_SENT } from "./linkAwayWords";
import type { OpenedElsewhere } from "./openedElsewhere";
import {
  type CommandMark,
  createShellIntegrationState,
  registerCwdHandler,
  registerOsc52ClipboardHandler,
  registerPromptTracker,
} from "./osc-handlers";
import {
  openPty,
  type PtyHandlers,
  type PtySession,
  type Reattached,
  type ReattachReply,
  type Replayed,
  reattachPty,
  type SizeAt,
} from "./pty-bridge";
import {
  askShellsAgain,
  type EndedNotice,
  READ_AGAIN_FAILED_EVENT,
  readShellsAgain,
} from "./reattach";
import {
  attachRemote,
  type RemoteTarget,
  TypingNotSent,
} from "./remote-bridge";
import {
  StartRefused,
  sayNothingStarted,
  startOnDesktop,
} from "./startOnDesktop";
import { noteTerminalActivity } from "./terminalNames";
import "../block/block.css";
import {
  ListenRefused,
  sayListenRefused,
} from "@/modules/notices/listenRefused";
import { ensureAgentActivityListener, isAgentActivePty } from "./agentActivity";
import {
  acquireSlot,
  applyBackgroundActive,
  applyCursorBlink,
  applyTheme as applyPoolTheme,
  applyScrollback,
  applyWebglPreference,
  configureRendererPool,
  discardRetainedSlot,
  disposeLeafSlot,
  ensureTerminalFace,
  focusSlot,
  focusSlotOnShow,
  getLiveSlotForLeaf,
  getSlotForLeaf,
  isLeafAltScreen,
  parkLeafSlot,
  poolSize,
  poolSlotStats,
  refreshLeafSlot,
  releaseSlot,
  setLeafOwnsSize,
  setSlotFocused,
} from "./rendererPool";
import { applySoftKeyboard, subscribeSoftKeyboard } from "./softKeyboard";
import {
  ownedByAnother,
  type Screen,
  sayTypingRefused,
  watchOwnership,
} from "./terminalOwner";
import { selectedText } from "./textLayer";

type Callbacks = {
  onSearchReady?: (addon: SearchAddon) => void;
  onExit?: (code: number) => void;
  onCwd?: (cwd: string) => void;
};

type Session = {
  pty: PtySession | null;
  ptyOpening: boolean;
  initialCwd: string | undefined;
  lastCwd: string | null;
  pendingExit: number | null;
  shellExited: boolean;
  callbacks: Callbacks;
  visibleNow: boolean;
  focusedNow: boolean;
  disposed: boolean;
  ready: Promise<void>;
  cols: number;
  rows: number;
  container: HTMLDivElement | null;
  snapshot: string | null;
  searchQuery: string | null;
  dormantRing: DormantRing;
  pendingInput: string;
  hasSlot: boolean;
  blocks: boolean;
  blockMode: BlockMode;
  blockListeners: Set<() => void>;
  blockDecorations: BlockDecorations | null;
  // Set by the block shell-input; called to pull focus back when the xterm
  // grid steals it at the prompt (e.g. on a click), so typing stays in the bar.
  inputFocus: (() => void) | null;
  // Per-leaf unsent shell-input text; the single workspace bar swaps it on focus change.
  inputDraft: string;
  // Live "input has text" flag from the block shell-input (gates the watermark).
  inputActive: boolean;
  // A command was submitted on this leaf; kills the watermark synchronously,
  // before the shell's OSC 133 C round-trips through the PTY.
  everSubmitted: boolean;
  // True if the slot was in alt-screen mode (TUI like vim, htop, dofek)
  // at the most recent release. Read once on the next bind to trigger a
  // SIGWINCH-driven repaint instead of replaying dormant bytes.
  altScreenAtRelease: boolean;
  // OSC 133 C..D window (or blocks running mode): a foreground process owns
  // the terminal, so the leaf must keep its live grid while hidden.
  commandRunning: boolean;
  hiddenReleaseTimer: ReturnType<typeof setTimeout> | null;
  spawnFailed: boolean;
  // Set: the leaf mirrors a desktop session instead of owning a local shell.
  remote: RemoteTarget | null;
  // Disposes the bound grid's snap-back to the desktop's size (remote only).
  gridLock: (() => void) | null;
  // What this phone's screen holds (remote only): the size the desktop gives
  // the terminal when this phone takes control. Never the grid's own size.
  screen: { cols: number; rows: number } | null;
  // Set while ANOTHER device owns this leaf's terminal, so this window may not
  // size it. `size` is what the PTY is at, null where the session is gone.
  takenElsewhere: { size: Screen | null } | null;
  // Stops watching who owns this leaf's session.
  ownerWatch: (() => void) | null;
  // Replays being parsed. A replay repeats the queries the shell once sent,
  // and xterm answers them as if typed; none may reach the live shell.
  replyMute: number;
  // The replay went to the dormant ring, so the next bind parses it.
  replayInRing: boolean;
  // The sizes the replay at the dormant ring's front was drawn at, counted
  // from its first byte; null when none are known.
  parkedSizes: SizeAt[] | null;
  // The last replay was the desktop's newest part only: older output is there.
  replayCut: boolean;
  // A mirrored replay has begun and not yet ended; its answers are muted.
  remoteReplaying: boolean;
  // The sizes the mirrored replay under way was drawn at; while set, its
  // bytes wait in `remoteReplay` to be parsed part by part at its end.
  remoteSizes: SizeAt[] | null;
  remoteReplay: Uint8Array[];
  // The write failure last said in the pane, until a write lands again: one
  // line per fault, never one per keystroke.
  writeFault: string | null;
  // Bytes reached this leaf, drawn yet or not.
  bytesCame: boolean;
  // Waiting for the grid named to paint this leaf's first bytes.
  drawWatch: { term: Terminal; stop: () => void } | null;
};

const sessions = new Map<number, Session>();
const closeGenerations = new WeakMap<Session, object>();

// The reader's keyboard choice is one choice for every terminal on screen. A
// split leaf beside the active one is focused by the very tap that would make
// it active, so it must carry the choice before that tap, not after. A leaf
// off screen gets it when it binds again.
subscribeSoftKeyboard(() => {
  for (const [leafId, s] of sessions) {
    if (s.hasSlot) applySoftKeyboard(getLiveSlotForLeaf(leafId)?.term.textarea);
  }
});

// Block-overlay viewport listeners, keyed by leafId at module scope so the
// overlay (a child) can subscribe before the parent effect creates the session.
const blockViewportListeners = new Map<number, Set<() => void>>();

const readyLeaves = new Set<number>();
const readyWaiters = new Map<
  number,
  { resolve: () => void; timer: ReturnType<typeof setTimeout> }[]
>();

function markSessionReady(leafId: number): void {
  if (readyLeaves.has(leafId)) return;
  readyLeaves.add(leafId);
  const waiters = readyWaiters.get(leafId);
  if (!waiters) return;
  readyWaiters.delete(leafId);
  for (const w of waiters) {
    clearTimeout(w.timer);
    w.resolve();
  }
}

export function whenSessionReady(
  leafId: number,
  timeoutMs = 4000,
): Promise<void> {
  if (readyLeaves.has(leafId)) return Promise.resolve();
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      const arr = readyWaiters.get(leafId);
      const i = arr?.findIndex((w) => w.timer === timer) ?? -1;
      if (arr && i >= 0) arr.splice(i, 1);
      resolve();
    }, timeoutMs);
    const arr = readyWaiters.get(leafId) ?? [];
    arr.push({ resolve, timer });
    readyWaiters.set(leafId, arr);
  });
}

const PENDING_INPUT_MAX = 256 * 1024;

// Input typed before the pty attaches is queued and flushed on attach. Cap the
// queue so a large paste into a still-spawning pane can't grow it without bound.
function queuePendingInput(s: Session, data: string): void {
  if (s.pendingInput.length + data.length > PENDING_INPUT_MAX) return;
  s.pendingInput += data;
}

/** Views that close a leaf whose terminal the desktop no longer has. */
const ptyGoneListeners = new Set<(leafId: number) => void>();

export function subscribePtyGone(cb: (leafId: number) => void): () => void {
  ptyGoneListeners.add(cb);
  return () => {
    ptyGoneListeners.delete(cb);
  };
}

/**
 * Every keystroke's way into `pty`. A write that fails is said in the pane: a
 * keystroke that reached nobody must never look typed.
 */
function writePty(
  leafId: number,
  s: Session,
  pty: PtySession,
  data: string,
): void {
  pty.write(data).then(
    () => {
      if (s.pty === pty) s.writeFault = null;
    },
    (e: unknown) => writeFailed(leafId, s, pty, e),
  );
}

// Link words are the phone's: RemoteNotConnected and a dropped link's
// RemoteError only ever come from its router.
const LINK_AWAY_WORDS = `This device can't reach your computer. ${TYPING_NOT_SENT}`;

/**
 * A refused keystroke in the pane's words. An ended mirror already says what
 * happened in plain words; anything else is the desktop's own text, flattened
 * to one line and headed so it reads as the reason typing failed.
 */
function refusalWords(e: unknown): string {
  if (e instanceof TypingNotSent) return e.message;
  const said = String(e)
    .replace(/[\x00-\x1f\x7f]/g, " ")
    .slice(0, 300);
  return `Typing did not reach this shell: ${said}`;
}

function writeFailed(
  leafId: number,
  s: Session,
  pty: PtySession,
  e: unknown,
): void {
  // A shell this leaf already let go of: its failures are not this one's.
  if (s.disposed || (s.pty !== null && s.pty !== pty)) return;
  if (isPtyGone(e)) {
    terminalGone(leafId, s);
    return;
  }
  // A keystroke inside another device's opener hold (DL-686 item 1) is said on
  // the cover, in a refused click's words. It stands on the terminal for its
  // hold, so a cover that comes up a moment later still says it. Never a line
  // in the pane: that stays in the scrollback, red, long after the hold, under
  // a terminal the person has since taken.
  if (parseHeld(String(e)) !== null) {
    standHeldRefusal(pty.id, e);
    sayTypingRefused(pty.id, String(e));
    return;
  }
  const link = isLinkFailure(e);
  // The link dropped under a write already sent: the shell may have run it,
  // and the reattach replay shows what it printed. "Not sent" would be a
  // guess, and a wrong one gets the command typed twice.
  if (link && !neverSent(e)) return;
  const fault = link ? LINK_AWAY_WORDS : refusalWords(e);
  if (s.writeFault === fault) return;
  s.writeFault = fault;
  const tone = link ? 33 : 31;
  deliverPtyBytes(
    leafId,
    textEncoder.encode(`\r\n\x1b[${tone}m[hylla] ${fault}\x1b[0m\r\n`),
  );
}

/**
 * The desktop no longer has this leaf's terminal: its restart ended it, and
 * its number is never handed out again. Said in the pane, where Enter starts a
 * new shell, and handed to whoever closes such tabs.
 */
function terminalGone(leafId: number, s: Session): void {
  if (s.shellExited) return;
  sayGone(leafId, s, "The desktop no longer has this terminal.");
  for (const cb of ptyGoneListeners) cb(leafId);
}

export function writeToSession(leafId: number, data: string): boolean {
  const s = sessions.get(leafId);
  if (!s || s.shellExited) return false;
  if (s.pty) {
    writePty(leafId, s, s.pty, data);
    return true;
  }
  queuePendingInput(s, data);
  return true;
}

export function submitToLeaf(leafId: number, text: string): void {
  const s = sessions.get(leafId);
  if (!s || s.shellExited) return;
  s.everSubmitted = true;
  // Bracketed paste keeps a multiline command atomic; trailing CR runs it.
  const data = text.includes("\n")
    ? `\x1b[200~${text}\x1b[201~\r`
    : `${text}\r`;
  if (s.pty) writePty(leafId, s, s.pty, data);
  else queuePendingInput(s, data);
}

export function interruptLeaf(leafId: number): void {
  const s = sessions.get(leafId);
  if (s?.pty) writePty(leafId, s, s.pty, "\x03");
}

export function leafCwd(leafId: number): string | null {
  return sessions.get(leafId)?.lastCwd ?? null;
}

export function navigateFocusedBlocks(dir: -1 | 1): boolean {
  for (const [, s] of sessions) {
    if (!s.visibleNow || !s.focusedNow || !s.blockDecorations) continue;
    s.blockDecorations.navigateBlocks(dir);
    return true;
  }
  return false;
}

export function clearLeafBlockSelection(leafId: number): boolean {
  return sessions.get(leafId)?.blockDecorations?.clearBlockSelection() ?? false;
}

export function leafGridSelection(leafId: number): string | null {
  const term = getSlotForLeaf(leafId)?.term;
  const sel = term ? selectedText(term) : "";
  return sel.length > 0 ? sel : null;
}

export function getLeafBlockMode(leafId: number): BlockMode {
  return sessions.get(leafId)?.blockMode ?? "prompt";
}

export function subscribeLeafBlockMode(
  leafId: number,
  cb: () => void,
): () => void {
  const s = sessions.get(leafId);
  if (!s) return () => {};
  s.blockListeners.add(cb);
  return () => {
    s.blockListeners.delete(cb);
  };
}

export function setLeafInputFocus(
  leafId: number,
  fn: (() => void) | null,
): void {
  const s = sessions.get(leafId);
  if (s) s.inputFocus = fn;
}

export function focusLeafInput(leafId: number): void {
  sessions.get(leafId)?.inputFocus?.();
}

export function getLeafDraft(leafId: number): string {
  return sessions.get(leafId)?.inputDraft ?? "";
}

export function setLeafDraft(leafId: number, text: string): void {
  const s = sessions.get(leafId);
  if (s) s.inputDraft = text;
}

export function setLeafInputActivity(leafId: number, active: boolean): void {
  const s = sessions.get(leafId);
  if (!s || s.inputActive === active) return;
  s.inputActive = active;
  const set = blockViewportListeners.get(leafId);
  if (set) for (const l of set) l();
}

export type WatermarkState = "visible" | "hidden" | "dead";

// Watermark gate: a block terminal that has never run a command, whose grid is
// still untouched, and whose input is empty. Synchronous so tab switches, slot
// rebinds and the Enter-to-OSC-133 gap never flash it over real content.
// "dead" is permanent and lets the component unmount for good. The grid check
// scans glyphs, not the cursor: the prompt integration prints a blank gap line
// at spawn, so the cursor sits below row 0 even on a visually empty terminal.
export function blockWatermarkState(leafId: number): WatermarkState {
  const s = sessions.get(leafId);
  if (!s || s.disposed) return "dead";
  if (s.everSubmitted || s.blockDecorations?.hasAnyBlock()) return "dead";
  if (!s.blockDecorations || s.inputActive) return "hidden";
  const slot = getSlotForLeaf(leafId);
  if (!slot) return "hidden";
  const buf = slot.term.buffer.active;
  if (buf.baseY > 0) return "dead";
  const rows = Math.min(buf.length, slot.term.rows);
  for (let i = 0; i < rows; i++) {
    if (buf.getLine(i)?.translateToString(true)) return "dead";
  }
  return "visible";
}

/**
 * Clear the scrollback and screen of the currently focused terminal, keeping
 * the active prompt line — macOS Terminal's ⌘K behaviour. Returns false when no
 * focused terminal slot is bound (e.g. focus is in the editor or AI panel).
 */
export function clearFocusedTerminal(): boolean {
  for (const [leafId, s] of sessions) {
    if (!s.visibleNow || !s.focusedNow) continue;
    const slot = getSlotForLeaf(leafId);
    if (!slot) continue;
    slot.term.clear();
    return true;
  }
  return false;
}

export function leafIdForPty(ptyId: number): number | null {
  for (const [leafId, s] of sessions) {
    if (s.pty?.id === ptyId) return leafId;
  }
  return null;
}

/** Views watching which session a leaf is bound to; the ownership cursor is one. */
const ptyIdListeners = new Map<number, Set<() => void>>();

/** Views watching every leaf's binding: saving the workspace is one. */
const anyPtyIdListeners = new Set<() => void>();

function notifyPtyId(leafId: number): void {
  for (const cb of ptyIdListeners.get(leafId) ?? []) cb();
  for (const cb of anyPtyIdListeners) cb();
}

export function subscribeAnyPtyId(cb: () => void): () => void {
  anyPtyIdListeners.add(cb);
  return () => {
    anyPtyIdListeners.delete(cb);
  };
}

/**
 * The session `leafId` types into, or null before one is bound. A view reads
 * it to ask the desktop who holds that session, so it cannot wait for the
 * binding to arrive as a keystroke.
 */
export function ptyIdForLeaf(leafId: number): number | null {
  return sessions.get(leafId)?.pty?.id ?? null;
}

/**
 * The desktop's own id for the shell behind `leafId`: the pty it opened
 * here, or the desktop session this page mirrors. `null` when neither.
 */
export function desktopPtyForLeaf(leafId: number): number | null {
  const s = sessions.get(leafId);
  return s?.pty?.id ?? s?.remote?.sessionId ?? null;
}

export function subscribePtyId(leafId: number, cb: () => void): () => void {
  let set = ptyIdListeners.get(leafId);
  if (!set) {
    set = new Set();
    ptyIdListeners.set(leafId, set);
  }
  set.add(cb);
  return () => {
    const live = ptyIdListeners.get(leafId);
    live?.delete(cb);
    if (live && live.size === 0) ptyIdListeners.delete(leafId);
  };
}

const replayCutListeners = new Map<number, Set<() => void>>();

/**
 * Whether the desktop sent `leafId` only the newest part of its terminal, so
 * the top of this phone's history is not the top of the terminal's.
 */
export function leafReplayCut(leafId: number): boolean {
  return sessions.get(leafId)?.replayCut ?? false;
}

export function subscribeReplayCut(leafId: number, cb: () => void): () => void {
  let set = replayCutListeners.get(leafId);
  if (!set) {
    set = new Set();
    replayCutListeners.set(leafId, set);
  }
  set.add(cb);
  return () => {
    const live = replayCutListeners.get(leafId);
    live?.delete(cb);
    if (live && live.size === 0) replayCutListeners.delete(leafId);
  };
}

function setReplayCut(leafId: number, s: Session, cut: boolean): void {
  if (s.replayCut === cut) return;
  s.replayCut = cut;
  for (const cb of replayCutListeners.get(leafId) ?? []) cb();
}

function leafBusy(s: Session): boolean {
  return s.commandRunning || (s.pty !== null && isAgentActivePty(s.pty.id));
}

const HIDDEN_RELEASE_DELAY_MS = 300;

// A parked hidden leaf went idle: give the post-command prompt a moment to
// render into the live buffer, then hand the slot back to the pool.
function scheduleHiddenRelease(leafId: number, s: Session): void {
  if (s.visibleNow || !s.hasSlot) return;
  cancelHiddenRelease(s);
  s.hiddenReleaseTimer = setTimeout(() => {
    s.hiddenReleaseTimer = null;
    if (s.disposed || s.visibleNow || !s.hasSlot) return;
    if (s.blocks || isLeafAltScreen(leafId) || leafBusy(s)) return;
    unbindLeafFromSlot(leafId, s);
  }, HIDDEN_RELEASE_DELAY_MS);
}

function cancelHiddenRelease(s: Session): void {
  if (s.hiddenReleaseTimer !== null) {
    clearTimeout(s.hiddenReleaseTimer);
    s.hiddenReleaseTimer = null;
  }
}

async function releaseIfIdle(leafId: number, s: Session): Promise<void> {
  const busy = await leafHasForegroundJob(leafId);
  if (busy || s.disposed || s.visibleNow || !s.hasSlot) return;
  if (s.blocks || isLeafAltScreen(leafId) || leafBusy(s)) return;
  unbindLeafFromSlot(leafId, s);
}

async function leafHasForegroundJob(leafId: number): Promise<boolean> {
  const s = sessions.get(leafId);
  if (!s?.pty || s.shellExited || s.remote) return false;
  try {
    return await invoke<boolean>("pty_has_foreground_job", { id: s.pty.id });
  } catch (e) {
    console.error("[hylla] pty_has_foreground_job failed for leaf", leafId, e);
    return false;
  }
}

function onLeafCommandState(leafId: number, running: boolean): void {
  const s = sessions.get(leafId);
  if (!s || s.commandRunning === running) return;
  s.commandRunning = running;
  if (!running) {
    scheduleHiddenRelease(leafId, s);
    return;
  }
  cancelHiddenRelease(s);
  // A command started in a hidden released leaf (e.g. submitted by the AI):
  // rebind its retained slot so output parses live instead of filling the
  // ring. Deferred: this callback fires inside xterm's parse loop and the
  // rebind touches the same terminal (fit/resize).
  if (!s.visibleNow && !s.hasSlot && s.container && !s.disposed) {
    setTimeout(() => {
      if (s.disposed || s.visibleNow || s.hasSlot || !s.container) return;
      if (!leafBusy(s)) return;
      bindLeafToSlot(leafId, s);
      parkLeafSlot(leafId);
    }, 0);
  }
}

function onAgentRunExited(ptyId: number): void {
  const leafId = leafIdForPty(ptyId);
  if (leafId === null) return;
  const s = sessions.get(leafId);
  if (s) scheduleHiddenRelease(leafId, s);
}

/**
 * Why typing sent now would reach no shell, or null when it would. The
 * bridge below and xterm's disabled stdin both drop typing without a word, so
 * a paste asks first and is never shown as done when it went nowhere.
 */
function typingRefusal(leafId: number, s: Session): string | null {
  if (s.replyMute > 0)
    return "it is redrawing its screen; try again in a moment";
  // Under a cover the grid takes no typing: the words point at the cover's
  // own button and say what the cover says.
  const cover = endedNotices.get(leafId);
  if (cover?.kind === "unread" && cover.running)
    return "Hylla could not connect to its shell, which is still running; use Try again on it";
  if (cover?.kind === "unread")
    return "Hylla could not read whether its shell runs; use Try again on it";
  if (cover !== undefined)
    return "its shell is not running; use Start a new shell on it";
  if (s.spawnFailed)
    return "its shell is not running; press Enter in it for a new shell";
  if (s.shellExited) return "its shell has ended";
  if (s.blocks && s.blockMode === "prompt")
    return "at a prompt it takes typing in the input bar below";
  return null;
}

configureRendererPool({
  resolveLeaf(leafId) {
    const s = sessions.get(leafId);
    if (!s) return null;
    return {
      writeToPty: (typed) => {
        if (s.replyMute > 0) return;
        // Shell spawn failed (bad cwd, missing binary): Enter retries.
        if (s.spawnFailed) {
          if (!typed.includes("\r")) return;
          // Unread is not ended: its old shell may still run, so Enter does
          // what the cover's button does and reads the shells again.
          if (endedNotices.get(leafId)?.kind !== "unread")
            void respawnSession(leafId);
          else if (s.remote) void readKeptAgain();
          else void askShellsAgain();
          return;
        }
        const data = applyTypedModifiers(typed);
        if (s.pty) writePty(leafId, s, s.pty, data);
        else queuePendingInput(s, data);
      },
      inputRefusal: () => typingRefusal(leafId, s),
      resizePty: (cols, rows) => {
        // The desktop owns a remote session's size; only its Size frames set
        // it. A terminal another device took is theirs on the same terms, and
        // the desktop would refuse the resize anyway — leaving this grid at a
        // width the shell is not using.
        if (s.remote || s.takenElsewhere) return;
        s.cols = cols;
        s.rows = rows;
        // A pane kept for a gone shell holds its session, which has no size.
        if (!s.shellExited) s.pty?.resize(cols, rows);
      },
      kickPty: (cols, rows) => {
        const pty = s.pty;
        if (
          !pty ||
          s.shellExited ||
          s.remote ||
          s.takenElsewhere ||
          cols <= 0 ||
          rows <= 0
        ) {
          return;
        }
        // Linux only emits SIGWINCH when the winsize ioctl actually
        // changes dims, so bump +1 row then restore. The TUI receives
        // (possibly two) SIGWINCHes and repaints from scratch.
        pty
          .resize(cols, rows + 1)
          .then(() => pty.resize(cols, rows))
          .catch((e) => console.warn("[hylla] kickPty failed:", e));
      },
    };
  },
  evictLeaf(leafId) {
    const s = sessions.get(leafId);
    if (!s) return;
    unbindLeafFromSlot(leafId, s);
  },
  isLeafFocused(leafId) {
    const s = sessions.get(leafId);
    return !!s && s.visibleNow && s.focusedNow;
  },
  isLeafBlocks(leafId) {
    return sessions.get(leafId)?.blocks ?? false;
  },
  isLeafBusy(leafId) {
    const s = sessions.get(leafId);
    return !!s && leafBusy(s);
  },
  isLeafVisible(leafId) {
    return sessions.get(leafId)?.visibleNow ?? false;
  },
  storeSnapshot(leafId, out) {
    const s = sessions.get(leafId);
    if (!s) return;
    s.snapshot = out.snapshot;
    adoptGridSize(s, out.cols, out.rows);
    s.altScreenAtRelease = out.altScreen;
  },
});

function ensureSession(
  leafId: number,
  initialCwd?: string,
  blocks = false,
  remote: RemoteTarget | null = null,
): Session {
  const existing = sessions.get(leafId);
  if (existing) return existing;

  const session: Session = {
    pty: null,
    ptyOpening: false,
    initialCwd,
    lastCwd: null,
    pendingExit: null,
    shellExited: false,
    callbacks: {},
    visibleNow: false,
    focusedNow: false,
    disposed: false,
    ready: Promise.resolve(),
    cols: 0,
    rows: 0,
    container: null,
    snapshot: null,
    searchQuery: null,
    dormantRing: new DormantRing(),
    pendingInput: "",
    hasSlot: false,
    blocks,
    blockMode: "prompt",
    blockListeners: new Set(),
    blockDecorations: null,
    inputFocus: null,
    inputDraft: "",
    inputActive: false,
    everSubmitted: false,
    altScreenAtRelease: false,
    commandRunning: false,
    hiddenReleaseTimer: null,
    spawnFailed: false,
    remote,
    gridLock: null,
    screen: null,
    takenElsewhere: null,
    ownerWatch: null,
    replyMute: 0,
    replayInRing: false,
    parkedSizes: null,
    replayCut: false,
    remoteReplaying: false,
    remoteSizes: null,
    remoteReplay: [],
    writeFault: null,
    bytesCame: false,
    drawWatch: null,
  };
  sessions.set(leafId, session);

  session.ready = (async () => {
    await ensureMonoFontsLoaded();
    // After detection, which decides what a blank face names.
    await ensureTerminalFace();
    await document.fonts.ready;
  })();

  return session;
}

/**
 * This phone's screen, for a leaf mirroring a desktop terminal. Sent before it
 * is needed: the desktop resizes to it the instant this phone takes control.
 */
export function reportRemoteScreen(
  leafId: number,
  cols: number,
  rows: number,
): void {
  const s = sessions.get(leafId);
  if (!s?.remote || s.disposed || !(cols > 0) || !(rows > 0)) return;
  if (s.screen?.cols === cols && s.screen.rows === rows) return;
  s.screen = { cols, rows };
  sayScreen(leafId, s);
}

/**
 * Each attach is a new connection to the desktop, which forgot the screen the
 * last one said; a replay starts every attach, so the screen goes again there.
 * That is also where a screen measured while the link was away goes: held in
 * `s.screen`, said once by the attach that brings the link back.
 */
function sayScreen(leafId: number, s: Session): void {
  const { pty, screen } = s;
  if (!pty || !screen) return;
  pty.resize(screen.cols, screen.rows).catch((e: unknown) => {
    // The link dot already says why the link failed; grid text about it would
    // outlive the link in the scrollback, blamed on this terminal. The screen
    // stays in `s.screen` for the attach that brings the link back.
    if (isLinkFailure(e)) return;
    // A screen the desktop refused leaves this phone's take-over at the
    // desktop's size, so it is said in the grid rather than swallowed.
    deliverPtyBytes(
      leafId,
      new TextEncoder().encode(
        `\r\n\x1b[31m[hylla] this device's size was refused: ${String(e).replace(/[\x00-\x1f\x7f]/g, " ")}\x1b[0m\r\n`,
      ),
    );
  });
}

function deliverPtyBytes(leafId: number, bytes: Uint8Array): void {
  const s = sessions.get(leafId);
  if (!s) return;
  if (bytes.length > 0) s.bytesCame = true;
  if (s.remoteReplaying && s.remoteSizes) {
    // A part is parsed at its size only once it is whole, and the link
    // splits parts across chunks wherever its frames end.
    s.remoteReplay.push(bytes.slice());
    return;
  }
  // Retained slots keep parsing live (render paused); the ring is only for
  // leaves whose buffer was stolen or never bound.
  const slot = getLiveSlotForLeaf(leafId);
  if (slot) {
    slot.term.write(bytes);
    watchFirstDraw(leafId, s);
  } else if (s.remoteReplaying) s.dormantRing.pushWhole(bytes);
  else s.dormantRing.push(bytes);
}

/**
 * The leaf has a screen once its grid has PAINTED bytes, not once they
 * arrived: xterm parses, then draws a frame later, and a cover lifted at the
 * arrival shows that blank frame. Armed wherever bytes go into a grid; a
 * grid that loses the leaf first leaves it to the next bind.
 */
function watchFirstDraw(leafId: number, s: Session): void {
  if (!s.bytesCame || s.disposed || leafHasScreen(leafId)) return;
  const term = getLiveSlotForLeaf(leafId)?.term;
  if (!term || s.drawWatch?.term === term) return;
  s.drawWatch?.stop();
  const stop = whenPainted(term, () => {
    if (s.drawWatch?.term === term) s.drawWatch = null;
    if (!s.disposed && isLeafGrid(leafId, term)) markLeafScreen(leafId);
  });
  s.drawWatch = { term, stop };
}

function stopDrawWatch(s: Session): void {
  s.drawWatch?.stop();
  s.drawWatch = null;
}

const SPAWN_RETRY_DELAY_MS = 250;

/**
 * A restored shell that is gone: it ended while no window held it, or its
 * terminal service stopped. Not a failure to start, and never retried: a
 * retry would start a new shell in its place. Its session is kept, so the
 * pane stays bound to it until the user starts a new shell or closes it.
 */
/**
 * A phone leaf's shell started on the computer: the leaf has nothing to bind,
 * and its tab becomes that terminal's mirror.
 */
class StartedOnDesktop extends Error {
  constructor(readonly opened: OpenedElsewhere) {
    super(`terminal ${opened.id} started on the computer`);
  }
}

/** Views that turn a leaf's tab into the mirror of what it started. */
const startedListeners = new Set<
  (leafId: number, opened: OpenedElsewhere) => void
>();

/**
 * Hears each phone leaf whose new shell started on the computer, so its tab
 * can become that terminal's mirror.
 */
export function subscribeStartedOnDesktop(
  cb: (leafId: number, opened: OpenedElsewhere) => void,
): () => void {
  startedListeners.add(cb);
  return () => {
    startedListeners.delete(cb);
  };
}

function startedOnDesktop(
  leafId: number,
  s: Session,
  opened: OpenedElsewhere,
): void {
  s.shellExited = true;
  if (startedListeners.size === 0) {
    sayGone(
      leafId,
      s,
      "This terminal started on your computer. Open it from Terminals.",
    );
    return;
  }
  for (const cb of startedListeners) cb(leafId, opened);
}

/** Views that drop a phone leaf whose ask never reached the computer. */
const nothingListeners = new Set<(leafId: number) => void>();

/**
 * Hears each phone leaf whose start the computer refused or never answered:
 * it holds no terminal on this device, so it is no terminal to list or show.
 */
export function subscribeNothingStarted(
  cb: (leafId: number) => void,
): () => void {
  nothingListeners.add(cb);
  return () => {
    nothingListeners.delete(cb);
  };
}

function nothingStarted(leafId: number, why: string): void {
  // Said where the link is: words in this grid would sit under its cover.
  sayNothingStarted(why);
  for (const cb of nothingListeners) cb(leafId);
}

class ShellGone extends Error {
  constructor(
    readonly session: PtySession,
    readonly why: string,
    /** Runs a callback once the shell's replay is drawn, which may be later. */
    readonly whenReplayed: (fn: () => void) => void,
  ) {
    super(why);
  }
}

/** What to tell the reader about a reattached shell that is gone, if it is. */
function goneWords(got: Reattached): string | null {
  if (got.lost) return got.lost;
  if (got.exited !== null && got.exited !== undefined) {
    return `This shell has ended (exit code ${got.exited}).`;
  }
  return null;
}

/**
 * The desktop's word that a shown terminal's shell was lost without an exit;
 * `LOST_EVENT` in `src-tauri/src/modules/pty/session.rs` must match.
 */
export const PTY_LOST_EVENT = "hylla:pty-lost";

let lostListening = false;

/** Terminals whose service stopped under this window, by number. */
const stoppedPtys = new Set<number>();

/**
 * Whether terminal `pty`'s shell went with a terminal service that stopped
 * while this window ran: nobody closed it, so its tab is kept (DL-661).
 */
export function stoppedUnder(pty: number): boolean {
  return stoppedPtys.has(pty);
}

function ensureLostListener(): void {
  if (lostListening || typeof window === "undefined") return;
  lostListening = true;
  void listen<{
    id: number;
    message: string;
    stopped?: boolean;
    unchecked?: boolean;
  }>(PTY_LOST_EVENT, (e) =>
    markPtyLost(
      e.payload.id,
      e.payload.message,
      e.payload.stopped === true,
      e.payload.unchecked === true,
    ),
  ).catch((e: unknown) => {
    sayListenRefused(
      new ListenRefused(
        PTY_LOST_EVENT,
        "a lost shell will not be heard",
        {
          title: "Hylla cannot hear when a shell is lost.",
          body: "If a shell is lost, its terminal will not say so or offer a new one.",
        },
        e,
      ),
    );
  });
}

/**
 * The desktop's word that a shown terminal's typing was dropped while the
 * terminal carried on; `INPUT_DROPPED_EVENT` in
 * `src-tauri/src/modules/pty/session.rs` must match.
 */
export const PTY_INPUT_DROPPED_EVENT = "hylla:pty-input-dropped";

let droppedListening = false;

function ensureInputDroppedListener(): void {
  if (droppedListening || typeof window === "undefined") return;
  droppedListening = true;
  void listen<{ id: number; undelivered: number; waited_ms: number }>(
    PTY_INPUT_DROPPED_EVENT,
    (e) => markInputDropped(e.payload.id, e.payload.waited_ms),
  ).catch((e: unknown) => {
    sayListenRefused(
      new ListenRefused(
        PTY_INPUT_DROPPED_EVENT,
        "dropped typing will not be said",
        {
          title: "Hylla cannot hear when typing is dropped.",
          body: "If a terminal's program stops taking input, its pane will not say what was lost.",
        },
        e,
      ),
    );
  });
}

/** The pane's words for typing the program in it never took. */
export function inputDroppedWords(waitedMs: number): string {
  const seconds = Math.max(1, Math.round(waitedMs / 1000));
  return `The program in this terminal did not read your typing for ${seconds} s, so what you typed then was lost. Type it again when the program answers.`;
}

/**
 * The program behind `ptyId` took none of its input for the input timeout:
 * that typing is gone, and the terminal carries on. Said once in the pane,
 * where the person is typing, in the same place a refused keystroke is said.
 */
export function markInputDropped(ptyId: number, waitedMs: number): void {
  const leafId = leafIdForPty(ptyId);
  if (leafId === null) return;
  const s = sessions.get(leafId);
  if (!s || s.remote || s.disposed) return;
  deliverPtyBytes(
    leafId,
    textEncoder.encode(
      `\r\n\x1b[33m[hylla] ${inputDroppedWords(waitedMs)}\x1b[0m\r\n`,
    ),
  );
}

/**
 * The shell behind `ptyId` was lost without an exit. Its pane stays with
 * the words, where an exit would close it, and Enter starts a new shell.
 * Where its terminal service stopped, the shell went with it: the tab is
 * kept ended at once, as one kept at a launch is (DL-661), so its cover says
 * why, no list of the new service closes it, and every phone lists it ended.
 */
export function markPtyLost(
  ptyId: number,
  message: string,
  stopped = false,
  unchecked = false,
): void {
  // Kept for a pane not bound to it yet, as a tab restored and never shown:
  // the new service's list must not read its going as a person's close.
  if (stopped) stoppedPtys.add(ptyId);
  const leafId = leafIdForPty(ptyId);
  if (leafId === null) return;
  const s = sessions.get(leafId);
  if (!s || s.remote || s.disposed) return;
  // A gone shell has no control for anyone to hold.
  releaseOwnerWatch(s);
  if (stopped)
    claimEndedShell(leafId, { kind: "ended", why: "stopped" }, ptyId);
  // A paused service may still hold the shell: said as unchecked, with Try
  // again, never as ended.
  else if (unchecked)
    claimEndedShell(
      leafId,
      { kind: "unread", error: message.replace(/[\x00-\x1f\x7f]/g, " ") },
      ptyId,
    );
  // Desktop-supplied text: control bytes stripped so it cannot drive the grid.
  sayGone(leafId, s, message.replace(/[\x00-\x1f\x7f]/g, " "));
}

async function openPtyWithRetry(
  leafId: number,
  s: Session,
  cwd: string | undefined,
  replaces?: number,
): Promise<PtySession> {
  // A connection attaches once; a retry could only fail on the spent handshake.
  if (s.remote) return openPtyForSession(leafId, s, cwd);
  try {
    return await openPtyForSession(leafId, s, cwd, replaces);
  } catch (e) {
    // Neither is a failure a moment's wait mends; a second ask would start
    // a second terminal on the computer.
    if (
      e instanceof ShellGone ||
      e instanceof ShellNotHere ||
      e instanceof ShellClosed ||
      e instanceof StartedOnDesktop ||
      e instanceof StartRefused
    )
      throw e;
    console.error("[hylla] openPty failed, retrying once:", e);
    await new Promise((r) => setTimeout(r, SPAWN_RETRY_DELAY_MS));
    if (s.disposed) throw e;
    return openPtyForSession(leafId, s, cwd, replaces);
  }
}

// Spawn failure must not flow through onExit: handleLeafExit closes the pane
// (or respawns the last one, which would loop). Show the error in the pane
// and let Enter retry instead of leaving a dead black grid.
function surfaceSpawnFailure(leafId: number, s: Session, e: unknown): void {
  if (e instanceof StartedOnDesktop) {
    startedOnDesktop(leafId, s, e.opened);
    return;
  }
  if (e instanceof StartRefused) {
    s.shellExited = true;
    s.spawnFailed = true;
    nothingStarted(leafId, e.message);
    return;
  }
  if (e instanceof ShellNotHere) {
    // The pane's cover says why and offers a new shell; Enter does too.
    s.shellExited = true;
    s.spawnFailed = true;
    return;
  }
  if (e instanceof ShellClosed) {
    s.shellExited = true;
    s.spawnFailed = true;
    for (const cb of shellClosedListeners) cb(leafId);
    return;
  }
  if (e instanceof ShellGone) {
    // Held, so the saved tab keeps naming it and closing the pane ends it.
    s.pty = e.session;
    notifyPtyId(leafId);
    // The replay can arrive after the reply that said the shell is gone;
    // the words belong under the screen they explain.
    s.shellExited = true;
    s.spawnFailed = true;
    e.whenReplayed(() => {
      if (!s.disposed) sayGone(leafId, s, e.why);
    });
    return;
  }
  console.error("[hylla] shell spawn failed:", e);
  s.shellExited = true;
  s.spawnFailed = true;
  const detail = String(e)
    .replace(/[\x00-\x1f\x7f]/g, " ")
    .slice(0, 300);
  deliverPtyBytes(
    leafId,
    new TextEncoder().encode(
      `\r\n\x1b[31m[hylla] failed to start shell: ${detail}\x1b[0m\r\n\x1b[2mpress Enter to retry\x1b[0m\r\n`,
    ),
  );
}

// Not through onExit either: that closes the pane, and this shell's screen is
// what the reader came back to see. It stays, the shell is marked gone, and
// Enter starts a new one.
function sayGone(leafId: number, s: Session, why: string): void {
  s.shellExited = true;
  s.spawnFailed = true;
  s.pendingInput = "";
  s.commandRunning = false;
  const words = new TextEncoder().encode(
    `\r\n\x1b[33m[hylla] ${why}\x1b[0m\r\n\x1b[2mPress Enter for a new shell.\x1b[0m\r\n`,
  );
  // A replay parked in the ring is drawn when the slot binds; the words go
  // after it, or they would sit above the screen they explain.
  if (s.replayInRing) s.dormantRing.push(words);
  else deliverPtyBytes(leafId, words);
}

const QUEUE_MARK = new Uint8Array(0);

/**
 * Whether `term` is still this leaf's grid. A reset queued behind a write runs
 * from xterm's parse timer, which outlives the terminal's dispose (a closed
 * pane, an idle reap); there it asks for a frame that reads a renderer that is
 * gone. A snap queued outside the write queue may run after the grid has
 * passed to another leaf.
 */
function isLeafGrid(leafId: number, term: Terminal): boolean {
  return getLiveSlotForLeaf(leafId)?.term === term;
}

// The reset rides the write queue: a bare reset() runs before output already
// queued is parsed, and that stale output would land on the fresh screen.
function resetForReplay(leafId: number, s: Session): void {
  s.snapshot = null;
  s.dormantRing = new DormantRing();
  s.parkedSizes = null;
  s.altScreenAtRelease = false;
  const term = getLiveSlotForLeaf(leafId)?.term;
  term?.write(QUEUE_MARK, () => {
    if (isLeafGrid(leafId, term)) term.reset();
  });
}

/**
 * A mirrored replay is muted as a reattach's is: it opens with the desktop
 * terminal's modes and repeats its queries, and xterm answers both as if
 * typed. Once per replay however many begin, since a link that drops
 * mid-replay begins another and never ends the first.
 */
function muteRemoteReplay(s: Session): void {
  if (s.remoteReplaying) return;
  s.remoteReplaying = true;
  s.replyMute++;
}

// Lifted once the replay parses: a grid draws it now, a ring when it binds.
function unmuteRemoteReplay(leafId: number, s: Session): void {
  if (!s.remoteReplaying) return;
  s.remoteReplaying = false;
  const term = getLiveSlotForLeaf(leafId)?.term;
  const sizes = s.remoteSizes;
  if (sizes) {
    const replay = joined(s.remoteReplay);
    s.remoteSizes = null;
    s.remoteReplay = [];
    if (term) {
      writeAtSizes(term, replayParts(replay, sizes, s), () => {});
      watchFirstDraw(leafId, s);
    } else {
      s.dormantRing.pushWhole(replay);
      s.parkedSizes = sizes;
    }
  }
  if (!term) {
    s.replayInRing = true;
    return;
  }
  term.write(QUEUE_MARK, () => {
    s.replyMute = Math.max(0, s.replyMute - 1);
  });
}

function applyRemoteSize(
  leafId: number,
  s: Session,
  cols: number,
  rows: number,
): void {
  s.cols = cols;
  s.rows = rows;
  if (cols <= 0 || rows <= 0) return;
  // Queued so output produced at the previous size is parsed at that size.
  const term = getLiveSlotForLeaf(leafId)?.term;
  term?.write(QUEUE_MARK, () => term.resize(cols, rows));
}

function endRemoteSession(
  leafId: number,
  s: Session,
  info: CloseInfo | null,
  error: ConnectionError | null,
): void {
  // The computer no longer has the terminal: said and closed as any gone
  // terminal is, wherever the phone learned it.
  if (error !== null && isPtyGone(error.message)) {
    s.pty = null;
    notifyPtyId(leafId);
    terminalGone(leafId, s);
    return;
  }
  endRemoteLeaf(leafId, s, "detached from desktop session", [
    info?.kind ?? "",
    info ? String(info.code) : "",
    info?.reason ?? "",
    error?.message ?? "",
  ]);
}

// No "press Enter to retry": a connection attaches once, so a retry would only
// fail on the spent handshake. Re-pairing opens a new leaf.
function surfaceAttachFailure(leafId: number, s: Session, e: unknown): void {
  console.error("[hylla] remote attach failed:", e);
  endRemoteLeaf(leafId, s, "could not attach to desktop session", [String(e)]);
}

function endRemoteLeaf(
  leafId: number,
  s: Session,
  what: string,
  detail: string[],
): void {
  s.shellExited = true;
  s.pty = null;
  notifyPtyId(leafId);
  s.pendingInput = "";
  s.commandRunning = false;
  const slot = getSlotForLeaf(leafId);
  if (slot) slot.term.options.disableStdin = true;
  // Server-supplied text: control bytes stripped so it cannot drive the grid.
  const why = detail
    .filter((p) => p.length > 0)
    .join(" ")
    .replace(/[\x00-\x1f\x7f]/g, " ");
  deliverPtyBytes(
    leafId,
    new TextEncoder().encode(`\r\n\x1b[31m[hylla] ${what}: ${why}\x1b[0m\r\n`),
  );
}

const textEncoder = new TextEncoder();

// A full replay needs no word: the screen simply comes back as it was.
const REPLAY_NOTE: Record<Replayed, string | null> = {
  full: null,
  truncated:
    "\r\n\x1b[2m[hylla] reconnected. Older output was trimmed.\x1b[0m\r\n",
  none: "\r\n\x1b[2m[hylla] reconnected. Earlier output was not kept.\x1b[0m\r\n",
};

/**
 * Holds a reattach's output until its reply says which message is the replay:
 * channel messages keep their order, but may arrive before or after the reply.
 */
function replayGate(leafId: number, s: Session) {
  let held: Uint8Array[] | null = [];
  let replay: ReattachReply | null = null;
  let afterReplay: (() => void)[] = [];
  const route = (bytes: Uint8Array) => {
    if (replay) {
      const got = replay;
      replay = null;
      writeReplay(leafId, s, bytes, got);
      const next = afterReplay;
      afterReplay = [];
      for (const fn of next) fn();
      return;
    }
    deliverPtyBytes(leafId, bytes);
  };
  return {
    onData: (bytes: Uint8Array) => {
      if (held) held.push(bytes);
      else route(bytes);
    },
    open: (got: ReattachReply) => {
      if (got.replayBytes > 0) replay = got;
      else noteReplay(leafId, got.replayed);
      const early = held ?? [];
      held = null;
      for (const bytes of early) route(bytes);
    },
    /** Runs `fn` once the replay is drawn: now, if it already is. */
    whenReplayed: (fn: () => void) => {
      if (replay) afterReplay.push(fn);
      else fn();
    },
  };
}

function noteReplay(leafId: number, replayed: Replayed): void {
  const note = REPLAY_NOTE[replayed];
  if (note) deliverPtyBytes(leafId, textEncoder.encode(note));
}

type ReplayPart = { bytes: Uint8Array; cols: number; rows: number };

/**
 * The replay cut where the terminal's size changed. A shell wraps a long line
 * for the width it has, writing a space and `\r\x1b[K` at the margin; read at
 * another width that erases the line's first row. Bytes before the first
 * known size, or with none known, are read at the reply's size.
 */
function replayParts(
  bytes: Uint8Array,
  sizes: SizeAt[] | undefined,
  now: { cols: number; rows: number },
): ReplayPart[] {
  const parts: ReplayPart[] = [];
  let from = 0;
  let size = { cols: now.cols, rows: now.rows };
  for (const next of sizes ?? []) {
    const at = Math.min(Math.max(next.at, from), bytes.length);
    if (at > from) parts.push({ bytes: bytes.subarray(from, at), ...size });
    from = at;
    size = { cols: next.cols, rows: next.rows };
  }
  parts.push({ bytes: bytes.subarray(from), ...size });
  return parts;
}

/**
 * Parses each part at the size it was drawn at, then returns the grid to the
 * size it had when the first part began, which is after any fit queued
 * ahead of it. `done` runs once all of it is parsed.
 */
function writeAtSizes(
  term: Terminal,
  parts: ReplayPart[],
  done: () => void,
): void {
  let back: [number, number] | null = null;
  term.write(QUEUE_MARK, () => {
    back = [term.cols, term.rows];
    replaySizing.set(term, (replaySizing.get(term) ?? 0) + 1);
  });
  for (const part of parts) {
    term.write(QUEUE_MARK, () => {
      if (part.cols > 0 && part.rows > 0) term.resize(part.cols, part.rows);
    });
    term.write(part.bytes);
  }
  term.write(QUEUE_MARK, () => {
    const left = (replaySizing.get(term) ?? 1) - 1;
    if (left > 0) replaySizing.set(term, left);
    else replaySizing.delete(term);
    done();
    if (back) term.resize(back[0], back[1]);
  });
}

/**
 * Grids parsing a replay part at the size it was drawn at, by how many such
 * replays are under way. A busy machine makes xterm stop between parts and
 * finish later; a mirrored grid's lock to the desktop's size runs in that gap,
 * and must leave the part's size alone until the replay puts the grid back.
 */
const replaySizing = new WeakMap<Terminal, number>();

/**
 * Hands the pool what arrived while the leaf had no grid. A replay parked at
 * the ring's front is parsed part by part at the sizes it was drawn at, unless
 * the ring dropped bytes since, when those sizes no longer line up with it.
 */
function drainParked(
  s: Session,
  write: (bytes: Uint8Array) => void,
  term: Terminal | undefined,
): void {
  const sizes = s.parkedSizes;
  s.parkedSizes = null;
  if (!term || !sizes || s.dormantRing.cut) {
    s.dormantRing.drain(write);
    return;
  }
  const chunks: Uint8Array[] = [];
  s.dormantRing.drain((bytes) => chunks.push(bytes.slice()));
  writeAtSizes(term, replayParts(joined(chunks), sizes, term), () => {});
}

function joined(chunks: Uint8Array[]): Uint8Array {
  const all = new Uint8Array(chunks.reduce((n, c) => n + c.length, 0));
  let at = 0;
  for (const chunk of chunks) {
    all.set(chunk, at);
    at += chunk.length;
  }
  return all;
}

function writeReplay(
  leafId: number,
  s: Session,
  bytes: Uint8Array,
  got: ReattachReply,
): void {
  s.replyMute++;
  if (bytes.length > 0) s.bytesCame = true;
  const term = getLiveSlotForLeaf(leafId)?.term;
  if (term) {
    writeAtSizes(term, replayParts(bytes, got.sizes, got), () => {
      s.replyMute = Math.max(0, s.replyMute - 1);
    });
    watchFirstDraw(leafId, s);
  } else {
    s.dormantRing.pushWhole(bytes);
    s.replayInRing = true;
    s.parkedSizes = got.sizes?.length ? got.sizes : null;
  }
  noteReplay(leafId, got.replayed);
}

/** Shells a reloaded page found still running, keyed by the leaf that held each. */
const restoredPty = new Map<number, number>();

/** The leaf's next open takes over `ptyId` instead of starting a new shell. */
export function claimRestoredPty(leafId: number, ptyId: number): void {
  restoredPty.set(leafId, ptyId);
}

/**
 * Restored leaves whose shell is gone with no person closing it, or could not
 * be read, and what each says. Kept from the boot until the person starts a
 * new shell or closes the pane (DL-661).
 */
const endedNotices = new Map<number, EndedNotice>();
const endedListeners = new Set<() => void>();

function setEndedNotice(leafId: number, notice: EndedNotice | null): void {
  if (notice === null) {
    if (!endedNotices.delete(leafId)) return;
  } else endedNotices.set(leafId, notice);
  for (const cb of endedListeners) cb();
}

/**
 * Kept panes' terminals, by leaf: a new shell asked for in one says which
 * terminal it takes the place of, so every phone showing that tab follows.
 */
const keptPty = new Map<number, number>();

/**
 * The leaf's next open says `notice` instead of starting a shell. `pty` is
 * the terminal its saved tab names, when it names one.
 */
export function claimEndedShell(
  leafId: number,
  notice: EndedNotice,
  pty?: number,
): void {
  if (pty !== undefined) keptPty.set(leafId, pty);
  setEndedNotice(leafId, notice);
}

/** What the leaf says in place of a shell, or null while it has one to show. */
export function endedNotice(leafId: number): EndedNotice | null {
  return endedNotices.get(leafId) ?? null;
}

export function subscribeEndedNotices(cb: () => void): () => void {
  endedListeners.add(cb);
  return () => {
    endedListeners.delete(cb);
  };
}

/**
 * A kept pane takes shell `pty`, started in its place from a phone: shown,
 * it binds it now; out of sight, it binds it when first shown, as a restored
 * shell is.
 */
export function fillKeptLeaf(leafId: number, pty: number): void {
  // A pane still bound to the lost connection of this same shell, as one a
  // paused service lost: it lets go and binds afresh, since closing it would
  // end the shell it is taking back.
  const s = sessions.get(leafId);
  if (s?.pty?.id === pty) {
    s.pty.release?.();
    s.pty = null;
  }
  claimRestoredPty(leafId, pty);
  keptPty.delete(leafId);
  setEndedNotice(leafId, null);
  if (sessions.has(leafId)) void respawnSession(leafId);
}

/**
 * On the phone: the desktop's terminals that are kept tabs with no shell
 * (DL-661), by number, and what each says. Read from each listing.
 */
const keptRemote = new Map<number, EndedNotice>();

/** Phone tabs opened on a kept terminal, waiting for a listing to say so. */
const listingWaiters = new Set<() => void>();

/**
 * Takes the computer's latest listing: every phone tab on a terminal the
 * desktop keeps ended says so at once, as the desktop's tab does, and none
 * attaches to it. One whose terminal is listed running again, as when the
 * desktop could read its shells after all, shows it again.
 */
export function setKeptOnDesktop(listed: readonly DesktopSessionInfo[]): void {
  keptRemote.clear();
  const running = new Map<number, DesktopSessionInfo>();
  for (const entry of listed) {
    const notice = keptNoticeOf(entry);
    if (notice !== null) keptRemote.set(entry.id, notice);
    else running.set(entry.id, entry);
  }
  const back: [number, Session, DesktopSessionInfo][] = [];
  for (const [leafId, s] of sessions) {
    if (s.disposed || !s.remote) continue;
    const notice = keptRemote.get(s.remote.sessionId);
    if (notice === undefined) {
      const live = running.get(s.remote.sessionId);
      if (live !== undefined && endedNotices.has(leafId))
        back.push([leafId, s, live]);
      continue;
    }
    // Every listing repeats it; only a change is news to the cover.
    if (JSON.stringify(endedNotices.get(leafId)) === JSON.stringify(notice))
      continue;
    // No shell is behind it now: typing would look sent and reach nobody.
    // Enter does what the cover's button does instead.
    s.shellExited = true;
    s.spawnFailed = true;
    s.pendingInput = "";
    setEndedNotice(leafId, notice);
  }
  // Its view never attached, or attached to nothing: the tab takes a fresh
  // one on the running terminal, as for a shell started in its place.
  for (const [leafId, s, live] of back) {
    setEndedNotice(leafId, null);
    startedOnDesktop(leafId, s, { id: live.id, shellPid: live.shell_pid });
  }
  // No terminal is left unread, so "still could not read" is no longer true.
  if (![...keptRemote.values()].some((n) => n.kind === "unread"))
    clearLinkNotice(READ_AGAIN_FAILED);
  const waiting = [...listingWaiters];
  listingWaiters.clear();
  for (const wake of waiting) wake();
}

/**
 * The computer's listing, read on the phone. Every open tab learns from it at
 * once whether the desktop keeps its terminal ended, so no tab, and no tab
 * opened from it, asks to attach to a shell that is not there.
 */
export async function readDesktopListing(): Promise<DesktopSessionInfo[]> {
  const listed = await listDesktopSessions();
  setKeptOnDesktop(listed);
  return listed;
}

/** The next listing the computer gives, once {@link setKeptOnDesktop} has it. */
function nextListing(): Promise<void> {
  return new Promise((wake) => listingWaiters.add(wake));
}

/** The link notice a failed ask to read the shells again is said under. */
const READ_AGAIN_FAILED = "terminal-read-again";

/** Said on the phone when the computer read again and still could not. */
const STILL_UNREAD =
  "Your computer still could not read which terminals are running. Each tab is kept as it was.";

let readFailedHeard: Promise<unknown> | null = null;

/**
 * Hears the desktop say a read asked for again still failed. Waited on before
 * the ask, so the answer to it is never missed.
 */
function hearReadAgainFailed(): Promise<unknown> {
  if (readFailedHeard === null) {
    readFailedHeard = listen(READ_AGAIN_FAILED_EVENT, () => {
      // Only while a tab here waits on that read: the words would name
      // nothing the reader can see.
      const waiting = [...endedNotices.values()].some(
        (n) => n.kind === "unread",
      );
      if (waiting) sayLinkNotice(READ_AGAIN_FAILED, STILL_UNREAD);
    }).catch((e: unknown) => {
      readFailedHeard = null;
      throw e;
    });
  }
  return readFailedHeard;
}

/**
 * The phone's "Try again" on a tab whose shells the desktop could not read
 * (DL-661 item 3): asks the computer, through the link, to read them again,
 * as its own Try again does. Its answer reaches every tab with the next list;
 * a read that fails again is said where the link is, in the desktop's words.
 * A failure to ask is said there too, and the tab stays as it was.
 */
export async function readKeptAgain(): Promise<void> {
  try {
    await hearReadAgainFailed();
    setKeptOnDesktop(await listDesktopSessions(true));
  } catch (e) {
    console.error("[hylla] asking the computer to read its terminals:", e);
    sayLinkNotice(
      READ_AGAIN_FAILED,
      "Could not ask your computer to read its terminals again. Try again.",
    );
  }
}

/**
 * The phone's "Start a new shell" on a kept tab: the computer starts one in
 * that tab's place, and this tab becomes its mirror. The desktop's own tab
 * takes the same shell, so both show one terminal. Never where the desktop
 * could not read whether the old shell still runs: a new one would take the
 * place of a shell that may be alive.
 */
export async function startKeptOnDesktop(leafId: number): Promise<void> {
  const s = sessions.get(leafId);
  if (!s || s.disposed || !s.remote) return;
  if (endedNotices.get(leafId)?.kind !== "ended") return;
  let opened: OpenedElsewhere;
  try {
    opened = await startOnDesktop({
      cols: s.cols > 0 ? s.cols : 80,
      rows: s.rows > 0 ? s.rows : 24,
      cwd: undefined,
      blocks: s.blocks,
      shell: usePreferencesStore.getState().terminalShell || undefined,
      replayRingBytes: usePreferencesStore.getState().terminalReplayRingBytes,
      replaces: s.remote.sessionId,
    });
  } catch (e) {
    // Said where the link is; the tab stays as it was, still kept.
    if (e instanceof StartRefused) sayNothingStarted(e.message);
    else {
      console.error("[hylla] starting a shell in a kept tab's place:", e);
      sayNothingStarted("No new shell started. Try again.");
    }
    return;
  }
  if (s.disposed) return;
  setEndedNotice(leafId, null);
  startedOnDesktop(leafId, s, opened);
}

/** A restored leaf whose shell is not here: never a failure, never retried. */
class ShellNotHere extends Error {
  constructor(readonly notice: EndedNotice) {
    super(
      notice.kind === "ended" ? `shell ended (${notice.why})` : notice.error,
    );
  }
}

const shellClosedListeners = new Set<(leafId: number) => void>();

/**
 * Hears of a restored pane whose shell a person closed, found when taking it
 * back failed: whoever closes such panes closes it (DL-660 item 2).
 */
export function subscribeShellClosed(cb: (leafId: number) => void): () => void {
  shellClosedListeners.add(cb);
  return () => {
    shellClosedListeners.delete(cb);
  };
}

/** A restored leaf whose shell a person closed: its pane goes. */
class ShellClosed extends Error {
  constructor() {
    super("its shell was closed");
  }
}

/** Restored leaves' declared launch commands, not yet run. */
const restoreLaunch = new Map<number, string>();

/**
 * The leaf's first NEW shell gets `cmd` typed into it. A leaf that takes its
 * live shell back drops it unrun, or a reload would type it into whatever that
 * shell is running.
 */
export function claimRestoreLaunch(leafId: number, cmd: string): void {
  restoreLaunch.set(leafId, cmd);
}

function runRestoreLaunch(leafId: number, s: Session, pty: PtySession): void {
  const cmd = restoreLaunch.get(leafId);
  if (cmd === undefined) return;
  // Once: a respawn after the shell exits is a plain shell.
  restoreLaunch.delete(leafId);
  const fault = launchCommandFault(cmd);
  if (fault) {
    deliverPtyBytes(
      leafId,
      textEncoder.encode(
        `\r\n\x1b[31m[hylla] this terminal's restart command was not run: ${fault}. Set it again from the tab's menu.\x1b[0m\r\n`,
      ),
    );
    return;
  }
  // Typed, not passed to the shell's argv: the tty holds it until the prompt
  // reads it, whatever shell the user runs.
  writePty(leafId, s, pty, `${cmd}\r`);
}

/** Where a shell this window opened itself delivers its output and its exit. */
function ownHandlers(leafId: number, s: Session): PtyHandlers {
  return {
    onData: (bytes) => deliverPtyBytes(leafId, bytes),
    onExit: (code) => {
      releaseOwnerWatch(s);
      // A shell that ended by itself is a terminal the person closed
      // (DL-685 item 2), shown or out of sight: its pane goes, never kept
      // ended, and the computer has already let its session go.
      s.shellExited = true;
      const ended = s.pty;
      s.pty = null;
      notifyPtyId(leafId);
      // The pane closes, so its session goes with it.
      void ended?.close();
      s.pendingInput = "";
      s.commandRunning = false;
      const slot = getSlotForLeaf(leafId);
      if (slot) slot.term.options.disableStdin = true;
      scheduleHiddenRelease(leafId, s);
      if (s.callbacks.onExit) s.callbacks.onExit(code);
      else s.pendingExit = code;
    },
  };
}

async function openPtyForSession(
  leafId: number,
  s: Session,
  cwd: string | undefined,
  replaces?: number,
): Promise<PtySession> {
  if (s.remote) {
    // Opened on a kept terminal, which has no shell: the list says what it
    // is now before anything asks to attach to it.
    if (s.remote.shellPid === 0 && !keptRemote.has(s.remote.sessionId)) {
      await nextListing();
      if (s.disposed) throw new Error("the tab closed before the list came");
    }
    // The desktop keeps this tab with no shell: nothing to attach to.
    const kept = keptRemote.get(s.remote.sessionId);
    if (kept !== undefined) {
      setEndedNotice(leafId, kept);
      throw new ShellNotHere(kept);
    }
    return attachRemote(s.remote, {
      onData: (bytes) => deliverPtyBytes(leafId, bytes),
      onSize: (cols, rows) => applyRemoteSize(leafId, s, cols, rows),
      onReplayBegin: (truncated) => {
        resetForReplay(leafId, s);
        // A link that dropped mid-replay leaves its part behind; this replay
        // is whole by itself.
        s.remoteSizes = null;
        s.remoteReplay = [];
        muteRemoteReplay(s);
        setReplayCut(leafId, s, truncated);
        sayScreen(leafId, s);
      },
      onReplaySizes: (sizes) => {
        if (s.remoteReplaying)
          s.remoteSizes = [...(s.remoteSizes ?? []), ...sizes];
      },
      onReplayEnd: () => unmuteRemoteReplay(leafId, s),
      onClose: (info, error) => endRemoteSession(leafId, s, info, error),
    });
  }
  // The phone never owns a terminal (DL-645 item 1): it starts one on the
  // computer, and the tab showing this leaf becomes that terminal's mirror.
  if (isPhoneBuild()) {
    const opened = await startOnDesktop({
      cols: s.cols > 0 ? s.cols : 80,
      rows: s.rows > 0 ? s.rows : 24,
      cwd,
      blocks: s.blocks,
      shell: usePreferencesStore.getState().terminalShell || undefined,
      replayRingBytes: usePreferencesStore.getState().terminalReplayRingBytes,
    });
    throw new StartedOnDesktop(opened);
  }
  const notHere = endedNotices.get(leafId);
  if (notHere !== undefined) throw new ShellNotHere(notHere);
  const handlers = ownHandlers(leafId, s);
  const live = restoredPty.get(leafId);
  if (live !== undefined) {
    // Once: a respawn after this shell exits must start a new one.
    restoredPty.delete(leafId);
    const gate = replayGate(leafId, s);
    let got: Reattached | null = null;
    try {
      got = await reattachPty(live, { ...handlers, onData: gate.onData });
    } catch (e) {
      // Only a shell the computer no longer runs is replaced. One that still
      // runs, or a list that cannot say, keeps the pane on it with Try
      // again: a second shell beside it would run its restart command again.
      const shells = await readShellsAgain();
      // A shell a person closed never comes back (DL-660 item 2): its pane
      // goes, with no new shell to run its restart command in.
      if (shells.kind === "read" && shells.closed.has(live)) {
        console.warn("[hylla] reattach failed, its shell was closed:", e);
        restoreLaunch.delete(leafId);
        throw new ShellClosed();
      }
      if (shells.kind !== "read" || shells.live.has(live)) {
        console.warn("[hylla] reattach failed, the shell it names kept:", e);
        const error = String(e).replace(/[\x00-\x1f\x7f]/g, " ");
        const notice: EndedNotice =
          shells.kind === "read"
            ? { kind: "unread", error, running: true }
            : { kind: "unread", error };
        claimEndedShell(leafId, notice, live);
        throw new ShellNotHere(notice);
      }
      console.warn("[hylla] reattach failed, its shell is gone:", e);
    }
    if (got) {
      gate.open(got);
      restoreLaunch.delete(leafId);
      const why = goneWords(got);
      if (why !== null)
        throw new ShellGone(got.session, why, gate.whenReplayed);
      return got.session;
    }
  }
  const startCols = s.cols > 0 ? s.cols : 80;
  const startRows = s.rows > 0 ? s.rows : 24;
  const pty = await openPty(
    startCols,
    startRows,
    handlers,
    cwd,
    s.blocks,
    usePreferencesStore.getState().terminalShell || undefined,
    usePreferencesStore.getState().terminalReplayRingBytes,
    replaces,
  );
  // Only resize if the bound dims changed during the spawn: a same-size
  // ResizePseudoConsole during conhost warmup is a known ConPTY trigger for
  // a console that never renders (blank tab).
  if (
    s.cols > 0 &&
    s.rows > 0 &&
    (s.cols !== startCols || s.rows !== startRows)
  ) {
    void pty.resize(s.cols, s.rows);
  }
  runRestoreLaunch(leafId, s, pty);
  return pty;
}

/** Times a local command for whoever waits on its end. */
function clockCommand(
  leafId: number,
  s: Session,
  running: boolean,
  mark: CommandMark,
): void {
  clockMark(leafId, running, mark, {
    skip: s.remote !== null || s.replyMute > 0,
  });
}

function applyBlockMode(leafId: number, mode: BlockMode): void {
  const s = sessions.get(leafId);
  if (!s) return;
  if ((s.blockMode === "prompt") !== (mode === "prompt")) {
    clockCommand(leafId, s, mode !== "prompt", {});
  }
  s.blockMode = mode;
  s.commandRunning = mode !== "prompt";
  const slot = getSlotForLeaf(leafId);
  if (slot) {
    const prompt = mode === "prompt";
    slot.term.options.disableStdin = prompt;
    // Disable the helper textarea at the prompt so a grid click can't focus the
    // xterm (no flashing cursor) and can't steal focus from the shell input.
    if (slot.term.textarea) slot.term.textarea.disabled = prompt;
    if (!prompt) {
      slot.term.focus();
    } else if (s.visibleNow && s.focusedNow) {
      const inputFocus = s.inputFocus;
      if (inputFocus) setTimeout(inputFocus, 0);
    }
  }
  for (const l of s.blockListeners) l();
}

function bindLeafToSlot(leafId: number, s: Session): void {
  if (!s.container) return;
  const altScreen = s.altScreenAtRelease;
  s.altScreenAtRelease = false;
  const replayInRing = s.replayInRing;
  s.replayInRing = false;
  // A leaf binds after its fonts load, which can be after its key row mounted,
  // so the keyboard the reader put away must be kept away here too. Twice: a
  // retained slot is focused inside the acquire, a fresh one only after it.
  applySoftKeyboard(getLiveSlotForLeaf(leafId)?.term.textarea);
  const slot = acquireSlot({
    leafId,
    container: s.container,
    snapshot: s.snapshot,
    altScreen,
    drainRing: (write, term) => drainParked(s, write, term),
    // Keep stdin alive after a spawn failure so Enter can trigger the retry.
    shellExited: s.shellExited && !s.spawnFailed,
    searchQuery: s.searchQuery,
    cols: s.cols,
    rows: s.rows,
    // The desktop owns a mirrored grid: the phone renders it whole and pans,
    // it never narrows it to fit. A terminal another device took is the same
    // case: its size is theirs until control comes back.
    ownsSize: s.remote === null && s.takenElsewhere === null,
    registerOsc: (term) => {
      // A replay re-parses old output. Its copies and directories are history,
      // and its trimmed start may have lost the marker that said a command
      // (untrusted output) was running.
      const replaying = () => s.replyMute > 0;
      if (s.blocks) {
        const osc52 = registerOsc52ClipboardHandler(term, undefined, replaying);
        const deco = new BlockDecorations(term, {
          onCwd: (next) => {
            markSessionReady(leafId);
            if (replaying()) return;
            if (s.lastCwd === next) return;
            s.lastCwd = next;
            s.callbacks.onCwd?.(next);
          },
          onMode: (mode) => applyBlockMode(leafId, mode),
          onViewport: () => {
            const set = blockViewportListeners.get(leafId);
            if (set) for (const l of set) l();
          },
        });
        s.blockDecorations = deco;
        const onGridFocus = () => {
          if (s.blockMode === "prompt") s.inputFocus?.();
        };
        term.textarea?.addEventListener("focus", onGridFocus);
        return [
          () => {
            s.blockDecorations = null;
            osc52();
            deco.dispose();
            term.textarea?.removeEventListener("focus", onGridFocus);
          },
        ];
      }
      // Shared in-command flag — see osc-handlers.ts. The prompt tracker
      // flips it on OSC 133 B/C/D/A; the cwd handler reads it to ignore OSC
      // 7 emitted by untrusted command output (remote SSH, `cat` of an
      // attacker file, etc.).
      const shellState = createShellIntegrationState();
      const prompt = registerPromptTracker(
        term,
        shellState,
        (running, mark) => {
          onLeafCommandState(leafId, running);
          clockCommand(leafId, s, running, mark);
          // A program started or ended: the terminal's name says which runs.
          if (!replaying()) noteTerminalActivity();
        },
      );
      const cwd = registerCwdHandler(
        term,
        (next) => {
          markSessionReady(leafId);
          if (replaying()) return;
          if (s.lastCwd === next) return;
          s.lastCwd = next;
          s.callbacks.onCwd?.(next);
          noteTerminalActivity();
        },
        shellState,
      );
      const osc52 = registerOsc52ClipboardHandler(term, undefined, replaying);
      return [prompt.dispose, cwd, osc52];
    },
    onSearchReady: (addon) => s.callbacks.onSearchReady?.(addon),
  });
  applySoftKeyboard(slot.term.textarea);
  if (replayInRing) {
    // The drain above queued the replay; replies stay muted until it parses.
    slot.term.write(QUEUE_MARK, () => {
      s.replyMute = Math.max(0, s.replyMute - 1);
    });
  }
  lockRemoteGrid(leafId, s);
  snapToOwnerSize(leafId, s);
  s.snapshot = null;
  s.hasSlot = true;
  // What the ring held is in this grid's queue now.
  watchFirstDraw(leafId, s);
  if (s.blocks) applyBlockMode(leafId, s.blockMode);
  if (s.lastCwd !== null) s.callbacks.onCwd?.(s.lastCwd);
  if (s.pendingExit !== null) {
    const code = s.pendingExit;
    s.pendingExit = null;
    s.callbacks.onExit?.(code);
  }
}

function unbindLeafFromSlot(leafId: number, s: Session): void {
  if (!s.hasSlot) return;
  releaseGridLock(s);
  stopDrawWatch(s);
  const out = releaseSlot(leafId);
  if (out) adoptGridSize(s, out.cols, out.rows);
  s.hasSlot = false;
}

// A local leaf's size follows its grid. A remote leaf's size is the desktop's,
// set only by Size frames, and a leaf another device took is at THEIR size: a
// grid this window did not size must never feed back.
function adoptGridSize(s: Session, cols: number, rows: number): void {
  if (s.remote || s.takenElsewhere) return;
  if (cols > 0) s.cols = cols;
  if (rows > 0) s.rows = rows;
}

function snapToDesktopSize(s: Session, term: Terminal): void {
  if (s.cols <= 0 || s.rows <= 0) return;
  if (replaySizing.has(term)) return;
  if (term.cols === s.cols && term.rows === s.rows) return;
  term.resize(s.cols, s.rows);
}

// Desktop output only renders right at the desktop's size, so a remote grid is
// put there on every bind and returned there by whatever resizes it. Deferred
// out of the resize emitter so no later listener sees a stale size.
function lockRemoteGrid(leafId: number, s: Session): void {
  releaseGridLock(s);
  const term = getLiveSlotForLeaf(leafId)?.term;
  if (!s.remote || !term) return;
  const sub = term.onResize(() => {
    queueMicrotask(() => {
      if (s.disposed || !isLeafGrid(leafId, term)) return;
      snapToDesktopSize(s, term);
    });
  });
  s.gridLock = () => sub.dispose();
  snapToDesktopSize(s, term);
}

function releaseGridLock(s: Session): void {
  s.gridLock?.();
  s.gridLock = null;
}

/**
 * Follows the PTY while ANOTHER device owns this leaf's terminal. One PTY, one
 * size (DL-361): a window that may not move the PTY may not move its own grid
 * either, or it draws every line wrapped at a column the shell is not using.
 * Control coming back hands the size decision to the fit again.
 */
function followOwner(leafId: number, s: Session): void {
  releaseOwnerWatch(s);
  const pty = s.pty;
  if (s.remote || !pty) return;
  s.ownerWatch = watchOwnership(pty.id, (word) => {
    if (s.disposed || s.pty?.id !== pty.id) return;
    s.takenElsewhere = ownedByAnother(word)
      ? { size: word?.size ?? null }
      : null;
    setLeafOwnsSize(leafId, s.takenElsewhere === null);
    snapToOwnerSize(leafId, s);
  });
}

function releaseOwnerWatch(s: Session): void {
  s.ownerWatch?.();
  s.ownerWatch = null;
  s.takenElsewhere = null;
}

// Queued so output produced at the previous size is parsed at that size.
function snapToOwnerSize(leafId: number, s: Session): void {
  const size = s.takenElsewhere?.size;
  if (!size) return;
  const term = getLiveSlotForLeaf(leafId)?.term;
  term?.write(QUEUE_MARK, () => term.resize(size.cols, size.rows));
}

function attachSession(
  leafId: number,
  container: HTMLDivElement,
  callbacks: Callbacks,
): void {
  const s = sessions.get(leafId);
  if (!s || s.disposed) return;
  s.callbacks = callbacks;
  s.container = container;

  if (s.visibleNow) bindLeafToSlot(leafId, s);
  // A mirrored terminal's id is the desktop's, and the desktop sends its
  // agent runs over the link, so every terminal hears them; only a local
  // shell can be lost here.
  ensureAgentActivityListener(onAgentRunExited);
  if (!s.remote) {
    ensureLostListener();
    ensureInputDroppedListener();
  }

  if (!s.pty && !s.ptyOpening && !s.shellExited) {
    s.ptyOpening = true;
    openPtyWithRetry(leafId, s, s.initialCwd)
      .then((pty) => {
        s.ptyOpening = false;
        if (s.disposed) {
          pty.close();
          return;
        }
        s.pty = pty;
        notifyPtyId(leafId);
        followOwner(leafId, s);
        if (s.pendingInput) {
          writePty(leafId, s, pty, s.pendingInput);
          s.pendingInput = "";
        }
        // A remote leaf's own grid is the desktop's size; what it says is its
        // screen, and only once it has measured one.
        if (s.remote) sayScreen(leafId, s);
        else if (s.cols > 0 && s.rows > 0) pty.resize(s.cols, s.rows);
      })
      .catch((e) => {
        s.ptyOpening = false;
        if (s.disposed) {
          if (e instanceof ShellGone) void e.session.close();
          return;
        }
        if (s.remote && !(e instanceof ShellNotHere))
          surfaceAttachFailure(leafId, s, e);
        else surfaceSpawnFailure(leafId, s, e);
      });
  }
}

function detachSession(leafId: number): void {
  const s = sessions.get(leafId);
  if (!s) return;
  unbindLeafFromSlot(leafId, s);
  s.callbacks = {};
  s.container = null;
}

export async function respawnSession(
  leafId: number,
  cwd?: string,
): Promise<void> {
  const s = sessions.get(leafId);
  if (!s || s.disposed) return;
  // A phone's kept tab starts its new shell on the computer, in its place.
  if (s.remote) {
    if (endedNotices.has(leafId)) await startKeptOnDesktop(leafId);
    return;
  }
  closeGenerations.set(s, {});
  // A kept pane's new shell names the terminal it takes the place of.
  const replaces = endedNotices.has(leafId) ? keptPty.get(leafId) : undefined;
  keptPty.delete(leafId);
  // The person asked: the shell it named is let go of, and a new one starts.
  setEndedNotice(leafId, null);
  s.pty?.close();
  s.pty = null;
  releaseOwnerWatch(s);
  s.snapshot = null;
  s.dormantRing = new DormantRing();
  s.shellExited = false;
  s.pendingExit = null;
  s.pendingInput = "";
  s.altScreenAtRelease = false;
  s.commandRunning = false;
  s.spawnFailed = false;
  s.replyMute = 0;
  s.replayInRing = false;
  s.parkedSizes = null;
  s.writeFault = null;
  cancelHiddenRelease(s);

  const slot = getSlotForLeaf(leafId);
  if (slot) {
    slot.term.options.disableStdin = false;
    slot.term.clear();
    slot.term.reset();
  } else {
    discardRetainedSlot(leafId);
  }

  s.ptyOpening = true;
  let pty: PtySession;
  try {
    pty = await openPtyWithRetry(leafId, s, cwd ?? s.initialCwd, replaces);
  } catch (e) {
    s.ptyOpening = false;
    if (!s.disposed) surfaceSpawnFailure(leafId, s, e);
    else if (e instanceof ShellGone) void e.session.close();
    return;
  }
  s.ptyOpening = false;
  if (s.disposed) {
    pty.close();
    return;
  }
  s.pty = pty;
  notifyPtyId(leafId);
  followOwner(leafId, s);
  if (s.pendingInput) {
    writePty(leafId, s, pty, s.pendingInput);
    s.pendingInput = "";
  }
  if (s.cols > 0 && s.rows > 0) pty.resize(s.cols, s.rows);
}

/** The shell an explicit close ends, including a mirror or an unclaimed restore. */
function explicitClosePty(
  leafId: number,
  remote?: RemoteTarget,
): number | null {
  const s = sessions.get(leafId);
  if (s?.shellExited) return null;
  return (
    remote?.sessionId ??
    s?.remote?.sessionId ??
    s?.pty?.id ??
    restoredPty.get(leafId) ??
    null
  );
}

export type ExplicitCloseIdentity = {
  leafId: number;
  ptyId: number | null;
  connection: RemoteTarget["connection"] | undefined;
  opening: boolean;
  generation: object | undefined;
};

/** A close must keep naming the shell whose process state was checked. */
export function captureExplicitClose(
  leafId: number,
  remote?: RemoteTarget,
): ExplicitCloseIdentity {
  const s = sessions.get(leafId);
  return {
    leafId,
    ptyId: explicitClosePty(leafId, remote),
    connection: (remote ?? s?.remote)?.connection,
    opening: Boolean(s?.ptyOpening),
    generation: s ? (closeGenerations.get(s) ?? s) : undefined,
  };
}

export function isExplicitCloseCurrent(
  target: ExplicitCloseIdentity,
  remote?: RemoteTarget,
): boolean {
  const current = captureExplicitClose(target.leafId, remote);
  const sameGeneration = target.generation === current.generation;
  const ended =
    sameGeneration && sessions.get(target.leafId)?.shellExited === true;
  return (
    !target.opening &&
    !current.opening &&
    sameGeneration &&
    (target.ptyId === current.ptyId || (ended && current.ptyId === null)) &&
    target.connection === current.connection
  );
}

/** Ends a shell only for a person's guarded close, never for view teardown. */
export async function endSessionExplicitly(
  leafId: number,
  remote?: RemoteTarget,
  target = captureExplicitClose(leafId, remote),
): Promise<void> {
  if (!isExplicitCloseCurrent(target, remote)) return;
  const id = target.ptyId;
  if (id !== null) await invoke("pty_end", { id });
}

export async function leafHasForegroundProcess(
  leafId: number,
  remote?: RemoteTarget,
  target = captureExplicitClose(leafId, remote),
): Promise<boolean> {
  if (!isExplicitCloseCurrent(target, remote)) return true;
  const id = target.ptyId;
  if (id === null) return false;
  try {
    const result = await invoke<boolean>("pty_has_foreground_process", {
      id,
    });
    return result;
  } catch (e) {
    console.error(
      "[hylla] pty_has_foreground_process failed for leaf",
      leafId,
      e,
    );
    // An unknown process state must not authorize ending the shell.
    return true;
  }
}

export function disposeSession(leafId: number): void {
  // A restored shell whose tab closed before it was ever shown is still this
  // leaf's to end.
  const unclaimed = restoredPty.get(leafId);
  if (unclaimed !== undefined) {
    restoredPty.delete(leafId);
    void invoke("pty_close", { id: unclaimed }).catch((e: unknown) =>
      console.error("[hylla] pty_close failed for restored shell", e),
    );
  }
  restoreLaunch.delete(leafId);
  keptPty.delete(leafId);
  setEndedNotice(leafId, null);
  forgetLeafScreen(leafId);
  const s = sessions.get(leafId);
  if (!s) return;
  s.disposed = true;
  commandForgotten(leafId);
  cancelHiddenRelease(s);
  releaseGridLock(s);
  stopDrawWatch(s);
  releaseOwnerWatch(s);
  disposeLeafSlot(leafId);
  s.hasSlot = false;
  s.snapshot = null;
  s.pty?.close();
  s.pty = null;
  notifyPtyId(leafId);
  s.pendingInput = "";
  sessions.delete(leafId);
  blockViewportListeners.delete(leafId);
  readyLeaves.delete(leafId);
  const waiters = readyWaiters.get(leafId);
  if (waiters) {
    readyWaiters.delete(leafId);
    for (const w of waiters) {
      clearTimeout(w.timer);
      w.resolve();
    }
  }
}

/**
 * A mirrored terminal is the paired computer's: its screen, its unsent input
 * and what its listing said go with the pairing. The next pairing's tabs
 * count their leaves from the same numbers, so a session kept here would
 * open under one of them with the old computer's text in it.
 */
function forgetPairedTerminals(): void {
  for (const [leafId, s] of [...sessions]) {
    if (s.remote !== null) disposeSession(leafId);
  }
  keptRemote.clear();
}
onPairingEnd(forgetPairedTerminals);

type Options = {
  leafId: number;
  container: React.RefObject<HTMLDivElement | null>;
  visible: boolean;
  focused?: boolean;
  initialCwd?: string;
  blocks?: boolean;
  remote?: RemoteTarget;
  onSearchReady?: (addon: SearchAddon) => void;
  onExit?: (code: number) => void;
  onCwd?: (cwd: string) => void;
};

export function useTerminalSession({
  leafId,
  container,
  visible,
  focused = true,
  initialCwd,
  blocks = false,
  remote,
  onSearchReady,
  onExit,
  onCwd,
}: Options) {
  const cbRef = useRef({ onSearchReady, onExit, onCwd });
  cbRef.current = { onSearchReady, onExit, onCwd };

  // initialCwd seeds the first PTY spawn only. It must NOT be an effect dep:
  // OSC 7 updates the leaf cwd on every `cd`, and re-running the bind effect
  // would detach/rebind the renderer slot (disposing block markers) on each cd.
  const initialCwdRef = useRef(initialCwd);
  initialCwdRef.current = initialCwd;

  // Fixed at session creation like initialCwd: a leaf never switches between
  // a local shell and a desktop session.
  const remoteRef = useRef(remote);
  remoteRef.current = remote;

  useEffect(() => {
    let cancelled = false;
    const s = ensureSession(
      leafId,
      initialCwdRef.current,
      blocks,
      remoteRef.current ?? null,
    );
    s.ready.then(() => {
      if (cancelled || s.disposed) return;
      const node = container.current;
      if (!node) return;
      attachSession(leafId, node, {
        onSearchReady: (a) => cbRef.current.onSearchReady?.(a),
        onExit: (c) => cbRef.current.onExit?.(c),
        onCwd: (c) => cbRef.current.onCwd?.(c),
      });
      if (s.visibleNow && s.focusedNow && !s.blocks) focusSlotOnShow(leafId);
    });
    return () => {
      cancelled = true;
      detachSession(leafId);
    };
  }, [leafId, container, blocks]);

  const [blockMode, setBlockMode] = useState<BlockMode>("prompt");
  useEffect(() => {
    if (!blocks) return;
    const s = ensureSession(leafId, initialCwdRef.current, blocks);
    setBlockMode(s.blockMode);
    const cb = () => setBlockMode(sessions.get(leafId)?.blockMode ?? "prompt");
    s.blockListeners.add(cb);
    return () => {
      s.blockListeners.delete(cb);
    };
  }, [leafId, blocks]);

  // The font follows the settings in the pool itself, for every slot.
  const scrollback = usePreferencesStore((p) => p.terminalScrollback);
  useEffect(() => {
    applyScrollback(scrollback);
  }, [scrollback]);

  const webglPref = usePreferencesStore((p) => p.terminalWebglEnabled);
  useEffect(() => {
    applyWebglPreference(webglPref);
  }, [webglPref]);

  const cursorBlink = usePreferencesStore((p) => p.terminalCursorBlink);
  useEffect(() => {
    applyCursorBlink(cursorBlink);
  }, [cursorBlink]);

  const bgActive = usePreferencesStore(
    (p) => p.backgroundKind === "image" && !!p.backgroundImageId,
  );
  useEffect(() => {
    applyBackgroundActive(bgActive);
  }, [bgActive]);

  useEffect(() => {
    const s = sessions.get(leafId);
    if (!s) return;
    s.visibleNow = visible;
    s.focusedNow = focused;
    if (visible) {
      cancelHiddenRelease(s);
      if (s.container && !s.hasSlot) bindLeafToSlot(leafId, s);
      else if (s.hasSlot) refreshLeafSlot(leafId);
      setSlotFocused(leafId, focused);
      if (focused && !blocks) focusSlotOnShow(leafId);
    } else if (s.hasSlot) {
      // Always park first (keeps the grid live, pauses rendering); release
      // only after confirming nothing owns the terminal. Sync signals (OSC
      // 133, agent detect) short-circuit; the async foreground-process check
      // covers shells without integration.
      parkLeafSlot(leafId);
      if (!s.blocks && !isLeafAltScreen(leafId) && !leafBusy(s)) {
        void releaseIfIdle(leafId, s);
      }
    }
  }, [leafId, visible, focused, blocks]);

  const write = useCallback(
    (data: string) => {
      const s = sessions.get(leafId);
      if (!s || s.shellExited) return;
      if (s.pty) writePty(leafId, s, s.pty, data);
      else queuePendingInput(s, data);
    },
    [leafId],
  );

  const focus = useCallback(() => focusSlot(leafId), [leafId]);

  const getBuffer = useCallback(
    (maxLines = 200): string | null => {
      const s = sessions.get(leafId);
      if (!s) return null;
      const slot = getLiveSlotForLeaf(leafId);
      if (slot) {
        const buf = slot.term.buffer.active;
        const total = buf.length;
        const lines: string[] = [];
        const start = Math.max(0, total - maxLines);
        for (let i = start; i < total; i++) {
          lines.push(buf.getLine(i)?.translateToString(true) ?? "");
        }
        while (lines.length && lines[lines.length - 1] === "") lines.pop();
        return lines.join("\n");
      }
      if (!s.snapshot) return "";
      const plain = stripAnsi(s.snapshot);
      const lines = plain.split(/\r?\n/);
      const tail = lines.slice(-maxLines);
      while (tail.length && tail[tail.length - 1] === "") tail.pop();
      return tail.join("\n");
    },
    [leafId],
  );

  const getSelection = useCallback(
    (): string | null => leafGridSelection(leafId),
    [leafId],
  );

  const applyTheme = useCallback(() => {
    applyPoolTheme();
  }, []);

  const selectBlockAt = useCallback(
    (clientY: number) =>
      sessions.get(leafId)?.blockDecorations?.selectBlockAt(clientY),
    [leafId],
  );

  const readBlockId = useCallback(
    (id: string) =>
      sessions.get(leafId)?.blockDecorations?.readById(id) ?? null,
    [leafId],
  );

  const subscribeBlocks = useCallback(
    (cb: () => void) => {
      let set = blockViewportListeners.get(leafId);
      if (!set) {
        set = new Set();
        blockViewportListeners.set(leafId, set);
      }
      set.add(cb);
      return () => {
        const live = blockViewportListeners.get(leafId);
        live?.delete(cb);
        if (live && live.size === 0) blockViewportListeners.delete(leafId);
      };
    },
    [leafId],
  );

  const visibleBlocks = useCallback(
    (): VisibleBlocks =>
      sessions.get(leafId)?.blockDecorations?.visibleBlocks() ?? {
        blocks: [],
        sticky: null,
      },
    [leafId],
  );

  const searchBlock = useCallback(
    (id: string, query: string) =>
      sessions.get(leafId)?.blockDecorations?.searchBlock(id, query) ?? [],
    [leafId],
  );

  const revealMatch = useCallback(
    (m: BlockMatch) => sessions.get(leafId)?.blockDecorations?.revealMatch(m),
    [leafId],
  );

  const clearSearch = useCallback(
    () => sessions.get(leafId)?.blockDecorations?.clearSearch(),
    [leafId],
  );

  return useMemo(
    () => ({
      write,
      focus,
      getBuffer,
      getSelection,
      applyTheme,
      blockMode,
      selectBlockAt,
      readBlockId,
      subscribeBlocks,
      visibleBlocks,
      searchBlock,
      revealMatch,
      clearSearch,
    }),
    [
      write,
      focus,
      getBuffer,
      getSelection,
      applyTheme,
      blockMode,
      selectBlockAt,
      readBlockId,
      subscribeBlocks,
      visibleBlocks,
      searchBlock,
      revealMatch,
      clearSearch,
    ],
  );
}

const ANSI_RE =
  /\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[()][AB012]|\x1b[78=>]|\x1bc|\x1b[NOP\]X^_]/g;

function stripAnsi(s: string): string {
  return s.replace(ANSI_RE, "");
}

export function terminalDebugStats() {
  const liveSessions = [...sessions.entries()].map(([leafId, s]) => ({
    leafId,
    pty: !!s.pty,
    visible: s.visibleNow,
    focused: s.focusedNow,
    hasSlot: s.hasSlot,
    ringBytes: s.dormantRing.byteLength(),
    snapshotLen: s.snapshot?.length ?? 0,
    shellExited: s.shellExited,
    cols: s.cols,
    rows: s.rows,
    // False while another device holds the terminal and its size is theirs.
    ownsSize: s.remote === null && s.takenElsewhere === null,
  }));
  const ringTotal = liveSessions.reduce((n, s) => n + s.ringBytes, 0);
  const snapshotTotal = liveSessions.reduce((n, s) => n + s.snapshotLen, 0);
  const slots = poolSlotStats();
  return {
    poolSize: poolSize(),
    webglContexts: slots.filter((s) => s.webgl).length,
    idleSlots: slots.filter((s) => s.leafId === null).length,
    slots,
    sessionCount: liveSessions.length,
    sessions: liveSessions,
    ringBytesTotal: ringTotal,
    snapshotCharsTotal: snapshotTotal,
    domCanvases: document.querySelectorAll("canvas").length,
    domScreens: document.querySelectorAll(".xterm-screen").length,
    domRows: document.querySelectorAll(".xterm-rows > div").length,
    jsHeapBytes:
      (performance as unknown as { memory?: { usedJSHeapSize: number } }).memory
        ?.usedJSHeapSize ?? null,
  };
}

if (import.meta.env?.DEV && typeof window !== "undefined") {
  (window as unknown as { __hyllaTerm?: unknown }).__hyllaTerm =
    terminalDebugStats;
}
