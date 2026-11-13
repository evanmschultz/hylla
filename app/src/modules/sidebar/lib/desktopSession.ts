import { deviceKind } from "@/lib/deviceKind";
import {
  ConnectionError,
  type ConnectionEvents,
  type ConnectionState,
  type RemoteConnection,
} from "@/lib/remote/connection";
import type { CloseInfo, ServerFrame } from "@/lib/remote/frames";
import {
  linkNotices,
  linkStatus,
  onLinkStatus,
  onPairingEnd,
  sayTerminalNotice,
  unsayTerminalNotice,
} from "@/lib/remote/linkStatus";
import { isPtyGone } from "@/lib/remote/ptyGone";
import { sessionName } from "@/modules/tabs/lib/sessionName";
import { computerWord } from "@/modules/terminal/lib/desktopName";
import {
  clearHeldRefusal,
  heldRefusal,
  onHeldRefusals,
  sayHeldRefusal,
} from "@/modules/terminal/lib/heldRefusal";
import {
  DESKTOP_DEVICE,
  rememberMyConnection,
} from "@/modules/terminal/lib/terminalOwner";
import { invoke, transformCallback } from "@tauri-apps/api/core";

/** Why the desktop holds a terminal off: `HeldWhy` in `share.rs`. */
export type HeldFor = "typing" | "opened";

/** The desktop's `session_held:` refusal (`Held` in `share.rs`), read. */
export type Held = {
  /** The holder's device, as the desktop labels its connection. */
  device: string;
  /** The holder's connection, as the desktop numbers it. */
  connection: number;
  /** Read from the `held_for` field, never from the words for a person. */
  heldFor: HeldFor;
  /** How long until the same bytes go through. */
  retryAfterMs: number;
};

const HELD_FOR: readonly string[] = [
  "typing",
  "opened",
] satisfies readonly HeldFor[];

/**
 * The desktop's `session_held:` refusal, or null for any other refusal. A
 * reason this app does not know is no hold it may guess at, so it is null
 * too. The name is a Rust `{:?}` string, which JSON reads for every name a
 * device can declare.
 */
export function parseHeld(refusal: string): Held | null {
  const m =
    /^session_held: pty \d+ [a-z ]+ by ("(?:[^"\\]|\\.)*") \(connection (\d+)\); held_for=([a-z_]+); retry_after_ms=(\d+)\s*$/.exec(
      refusal,
    );
  if (!m || !HELD_FOR.includes(m[3])) return null;
  let device: string;
  try {
    device = String(JSON.parse(m[1]));
  } catch {
    device = m[1].slice(1, -1);
  }
  return {
    device,
    connection: Number(m[2]),
    heldFor: m[3] as HeldFor,
    retryAfterMs: Number(m[4]),
  };
}

/**
 * `refusal` standing on terminal `pty` in `words`. A typing hold's words stand
 * for as long as that hold, renewed while its holder goes on typing
 * (`heldRefusal.ts`). An opener's hold is shorter than a person reads, so its
 * words stand until the next act or until the cover goes, never on its clock.
 */
export function standHeldRefusal(
  pty: number,
  refusal: unknown,
  words: string = refusalText(refusal),
): void {
  const held = parseHeld(String(refusal));
  sayHeldRefusal(
    pty,
    words,
    held === null || held.heldFor === "opened" ? null : held.retryAfterMs,
    held?.connection ?? null,
  );
}

/** The holder's device named by a `session_held:` refusal, or null. */
export function heldBy(refusal: string): string | null {
  return parseHeld(refusal)?.device ?? null;
}

/**
 * The holder as the READER can honestly be told, or null where it cannot be
 * named. The refusal carries the DESKTOP's label for the holder, and two
 * connections can carry one label — a phone that reconnected, a second view
 * from this one. Telling a reader their own phone is holding the terminal is
 * worse than not naming it at all, so a name this device also answers to is
 * never said back.
 */
export function heldByOther(refusal: string): string | null {
  const who = heldBy(refusal);
  return who === null || who === thisDevice() ? null : who;
}

/**
 * `heldByOther` in the reader's words: the desktop's own label for itself
 * is a Rust string, and every view names the computer one way (DL-685 item 4).
 */
export function holderWord(refusal: string): string | null {
  const who = heldByOther(refusal);
  return who === DESKTOP_DEVICE ? computerWord(true) : who;
}

/**
 * What a refused take or keystroke says: short, and never silent. Named only
 * where the name is not this reader's own — a line telling you your own phone
 * holds the terminal is worse than one that names nobody.
 */
export function refusalText(refusal: unknown): string {
  const text = String(refusal);
  const held = parseHeld(text);
  if (held === null) return "Could not take control. Try again.";
  const name = holderWord(text) ?? "Someone else";
  // Inside an opener's hold nobody has typed: say what is true.
  if (held.heldFor === "opened") {
    return `${name} just opened this terminal. Try again.`;
  }
  return `${name} is typing. Try again.`;
}

/**
 * Milliseconds the desktop says the other side keeps the session, or null for
 * a refusal that is not a wait. This is what makes a hold self-clearing:
 * nothing is shown and nothing is pressed, the same bytes go again.
 */
export function retryAfterMs(refusal: string): number | null {
  return parseHeld(refusal)?.retryAfterMs ?? null;
}

/**
 * The desktop's declared typing wait, as the attach reply carries it: how long
 * this phone keeps resending before it says so. Declared on the desktop beside
 * the hold it waits out, never compiled in here, and absent it the phone
 * refuses to wait rather than inventing a bound.
 */
function declaredWaitLimit(reply: unknown): number | null {
  const ms = (reply as { typingWaitLimitMs?: unknown } | null)
    ?.typingWaitLimitMs;
  return typeof ms === "number" && Number.isFinite(ms) && ms > 0 ? ms : null;
}

/** A desktop terminal the phone may attach, as `remote_sessions` answers. */
export type DesktopSessionInfo = {
  id: number;
  cols: number;
  rows: number;
  shell_pid: number;
  /**
   * Set for a desktop tab whose shell ended with nobody closing it (DL-661):
   * no shell runs, so there is nothing to attach, and the phone shows the
   * desktop's tab as it is. `KeptTab` in `src-tauri/src/modules/pty/mod.rs`.
   */
  kept?: KeptOnDesktop;
  /**
   * The kept tab's terminal this one was started in place of, on either
   * device: a phone showing that tab follows it here.
   */
  replaces?: number;
};

/** Why a kept tab's shell is gone, as the desktop says it. */
export type KeptWhy = "restart" | "stopped" | "unread";

export type KeptOnDesktop = { name: string; why: KeptWhy };

function isKept(kept: unknown): kept is KeptOnDesktop {
  if (typeof kept !== "object" || kept === null) return false;
  const k = kept as Record<string, unknown>;
  return (
    typeof k.name === "string" &&
    (k.why === "restart" || k.why === "stopped" || k.why === "unread")
  );
}

/**
 * What the screen says for {@link DesktopSessionsMalformed}. The computer did
 * answer, so it is never "could not reach"; what it sent is for a developer.
 */
export const SESSIONS_UNREADABLE =
  "Your computer sent a terminal list this device cannot read.";

/** The computer answered `remote_sessions` with something that is not a list of terminals. */
export class DesktopSessionsMalformed extends Error {
  constructor(readonly answer: unknown) {
    super(
      `remote_sessions answered ${clean(JSON.stringify(answer) ?? String(answer))}, not a list of terminals`,
    );
  }
}

function isSessionInfo(entry: unknown): entry is DesktopSessionInfo {
  if (typeof entry !== "object" || entry === null) return false;
  const e = entry as Record<string, unknown>;
  return (
    ["id", "cols", "rows", "shell_pid"].every((k) =>
      Number.isSafeInteger(e[k]),
    ) &&
    (e.kept === undefined || isKept(e.kept)) &&
    (e.replaces === undefined || Number.isSafeInteger(e.replaces))
  );
}

/**
 * The computer's terminals. The answer crosses the link from another program,
 * so it is checked here, once: everything that reads the list may then trust
 * it, and a bad answer is one plain error rather than a crash wherever it is
 * first read.
 *
 * `readAgain` also asks the computer's window to read which of its shells
 * still run, as its own Try again does, for a tab it could not read; the
 * list that read changes comes after, as every change does.
 */
export async function listDesktopSessions(
  readAgain = false,
): Promise<DesktopSessionInfo[]> {
  const askedIn = listingGeneration;
  const answer = await invoke<unknown>(
    "remote_sessions",
    readAgain ? { readAgain: true } : undefined,
  );
  if (!Array.isArray(answer) || !answer.every(isSessionInfo)) {
    throw new DesktopSessionsMalformed(answer);
  }
  // An answer asked before the pairing ended lists the computer that is gone.
  if (askedIn === listingGeneration) held = answer;
  return answer;
}

/** The last list the paired computer gave, or null before one came. */
let held: DesktopSessionInfo[] | null = null;
/** Moves on each forget, so a read asked before it is never held after it. */
let listingGeneration = 0;

// Another computer's terminals are never this one's.
onPairingEnd(forgetDesktopListing);

/**
 * The computer's terminals as last read. The phone reads them for as long as
 * it is paired and again each time one opens or closes, so a list opened now
 * shows them at once while its own read crosses the link.
 */
export function heldDesktopListing(): DesktopSessionInfo[] | null {
  return held;
}

/** Drops the held list, as when the pairing ends. */
export function forgetDesktopListing(): void {
  held = null;
  listingGeneration += 1;
}

/**
 * Whether a keystroke has been held past the declared limit. A hold of exactly
 * the limit is still permitted, which is what the desktop's `past_wait_limit`
 * says too: a limit the two sides read differently drops a keystroke on one
 * side while the other is still holding it.
 */
export function pastWaitLimit(waitedMs: number, limitMs: number): boolean {
  return waitedMs > limitMs;
}

/** Shown to whoever this device's typing lock refuses, so it must name one. */
export function thisDevice(): string {
  if (typeof navigator === "undefined") return "device";
  return deviceKind() ?? (navigator.platform.trim() || "device");
}

/**
 * The holder, never under a name this reader also answers to: the desktop
 * labels connections, not devices, so a phone that reconnected carries the
 * label of the phone reading this.
 */
export function whoHasIt(device: string): string {
  return device === thisDevice() ? "Someone else" : device;
}

/** Tauri's wire form of a Channel argument (`Channel.toJSON`). */
const CHANNEL_PREFIX = "__CHANNEL__:";

type ChannelMessage = { message: unknown; index: number };
type ChannelEnd = { end: true; index: number };

const ENDED: CloseInfo = {
  kind: "session-ended",
  code: 1000,
  reason: "the desktop session ended",
};

const UNPAIRED: CloseInfo = {
  kind: "normal",
  code: 1000,
  reason: "this device is no longer paired with that desktop",
};

/** `[at, cols, rows]` triples, or null when any entry is not one. */
function replaySizes(
  raw: unknown,
): { at: number; cols: number; rows: number }[] | null {
  if (!Array.isArray(raw)) return null;
  const sizes = [];
  for (const entry of raw) {
    if (
      !Array.isArray(entry) ||
      entry.length !== 3 ||
      !entry.every((n) => Number.isSafeInteger(n) && n >= 0)
    ) {
      return null;
    }
    const [at, cols, rows] = entry as number[];
    sizes.push({ at, cols, rows });
  }
  return sizes;
}

function toFrame(message: unknown): ServerFrame | null {
  // By tag, not `instanceof`: a buffer from another realm is still bytes.
  if (Object.prototype.toString.call(message) === "[object ArrayBuffer]") {
    return { kind: "output", data: new Uint8Array(message as ArrayBuffer) };
  }
  if (typeof message !== "object" || message === null) return null;
  const m = message as {
    size?: { cols?: unknown; rows?: unknown };
    replay?: unknown;
    truncated?: unknown;
  };
  if (typeof m.size?.cols === "number" && typeof m.size.rows === "number") {
    return { kind: "size", cols: m.size.cols, rows: m.size.rows };
  }
  if (m.replay === "begin" && typeof m.truncated === "boolean") {
    return { kind: "replay-begin", truncated: m.truncated };
  }
  if (m.replay === "sizes") {
    const sizes = replaySizes((message as { sizes?: unknown }).sizes);
    return sizes ? { kind: "replay-sizes", sizes } : null;
  }
  if (m.replay === "end") return { kind: "replay-end" };
  return null;
}

function badReplaySize(message: unknown): string {
  const raw = (message as { sizes?: unknown }).sizes;
  const entries = Array.isArray(raw) ? raw : [raw];
  const index = Array.isArray(raw)
    ? entries.findIndex(
        (entry) =>
          !Array.isArray(entry) ||
          entry.length !== 3 ||
          !entry.every((n) => Number.isSafeInteger(n) && n >= 0),
      )
    : 0;
  const short = shortReplayValue(entries[index]);
  return `Resize history entry ${index} could not be read: ${short}. Earlier output may wrap differently; the terminal is still connected.`;
}

function shortReplayValue(value: unknown): string {
  const preview = (v: unknown, depth: number): string => {
    if (typeof v === "string") {
      return `${JSON.stringify(clean(v.slice(0, 120)))}${v.length > 120 ? "…" : ""}`;
    }
    if (v === null) return "null";
    if (Array.isArray(v)) {
      if (depth === 2) return "[…]";
      const parts = [];
      for (let i = 0; i < Math.min(v.length, 4); i++) {
        parts.push(preview(v[i], depth + 1));
      }
      if (v.length > 4) parts.push("…");
      return `[${parts.join(",")}]`;
    }
    if (typeof v === "object") return "{…}";
    if (typeof v === "number" || typeof v === "boolean") return String(v);
    return typeof v;
  };
  try {
    const text = preview(value, 0);
    return text.length > 120 ? `${text.slice(0, 120)}…` : text;
  } catch {
    return "unreadable value";
  }
}

function clean(text: string): string {
  return text.replace(/[\x00-\x1f\x7f]/g, " ");
}

/**
 * One desktop PTY over `remote_pty_attach`, shaped as the connection a remote
 * terminal leaf drives. Both sides stay live on the session: control follows
 * whoever types, and keystrokes held off — by the other side's burst or by the
 * link being away — wait here and land in order rather than being refused to
 * the person typing them. Only the declared wait limit ends that hold, and it
 * says so when it does: in the grid for a hold the other side made, where the
 * link is shown for one the link made.
 * The stream arrives on a raw callback rather than a `Channel` because a
 * `Channel` never reports its end, and the end is how the phone learns the
 * desktop session is gone.
 */
export function desktopSession(device: string): {
  connection: RemoteConnection;
} {
  const listeners: {
    [K in keyof ConnectionEvents]: Set<(p: ConnectionEvents[K]) => void>;
  } = {
    sessions: new Set(),
    frame: new Set(),
    close: new Set(),
    error: new Set(),
  };
  let state: ConnectionState = "authenticated";
  let ptyId: number | null = null;

  // What the desktop held off, oldest first. Order is kept here rather than by
  // the desktop: one queue per session is the only place that can know what
  // this phone typed in what order.
  const waiting: Uint8Array[] = [];
  let resend: ReturnType<typeof setTimeout> | null = null;
  // Bounds the wait for the link itself, as `resend` bounds the wait for the
  // other side's burst: the same declared limit, and nothing else can end it.
  let offline: ReturnType<typeof setTimeout> | null = null;
  // When the current away-wait began, so the time it spends counts against the
  // head keystroke's total even when the link returns before the limit.
  let offlineSince: number | null = null;
  // How long the head of the queue has been held, by every reason together.
  let waitedMs = 0;
  let waitLimitMs: number | null = null;
  // Whether any attach has answered yet. Until one has, a missing limit means
  // "not said yet", not "declared none", and nothing is written: a refusal
  // read against a limit that has not arrived would be judged against a
  // declaration the desktop may well have made.
  let limitKnown = false;
  let sending = false;
  // Each attach has its own stream; a reply or a message from a spent one
  // belongs to a link that is already gone.
  let generation = 0;
  let linkLive = true;
  let offLink: (() => void) | null = null;
  let offPairing: (() => void) | null = null;

  const emit = <K extends keyof ConnectionEvents>(
    type: K,
    payload: ConnectionEvents[K],
  ) => {
    for (const fn of listeners[type]) fn(payload);
  };

  // Whether this view's own stream is up on the link that is up now. The link
  // being live is not enough: until the attach over it has answered, nothing
  // the desktop prints reaches this view.
  let streaming = false;
  let drawn = false;
  const streamingListeners = new Set<(streaming: boolean) => void>();
  const setStreaming = (next: boolean) => {
    if (next === streaming) return;
    streaming = next;
    for (const fn of [...streamingListeners]) fn(next);
  };

  const end = (info: CloseInfo) => {
    if (state === "closed") return;
    state = "closed";
    setStreaming(false);
    takeDownHoldBand();
    if (resend !== null) clearTimeout(resend);
    resend = null;
    if (offline !== null) clearTimeout(offline);
    offline = null;
    offlineSince = null;
    waiting.length = 0;
    offLink?.();
    offLink = null;
    offPairing?.();
    offPairing = null;
    emit("close", info);
  };

  const fail = (err: ConnectionError) => {
    if (state === "closed") return;
    emit("error", err);
    end({ kind: "other", code: 0, reason: err.message });
  };

  const notice = (text: string) =>
    emit("frame", {
      kind: "output",
      data: new TextEncoder().encode(
        `\r\n\x1b[31m[hylla] ${clean(text)}\x1b[0m\r\n`,
      ),
    });

  /**
   * Ends the away window WITHOUT charging it. The clock is the head
   * keystroke's, so it cannot outlive the queue: an empty queue is holding
   * nothing, and time charged for it would spend the next keystroke's whole
   * bound before it was typed — dropping it early under a notice claiming it
   * was held for the full declared limit.
   */
  const forgetWaitForLink = () => {
    if (offline !== null) clearTimeout(offline);
    offline = null;
    offlineSince = null;
  };

  /**
   * No count in the notice: a queued chunk is one keystroke or a whole paste,
   * so any number would be wrong for one of them. Every drop is said in the
   * band above the terminal, never in its grid: text in the grid sits under
   * the cover, faint and cut off, and reads as the shell's own output (Rule
   * Zero). It names the terminal, and goes when the person moves to another
   * one (DL-685 item 5).
   */
  const dropWaiting = (why: string) => {
    sayDropped(`${notSent()}: ${why}.`);
  };

  const notSent = () =>
    `Typing in ${ptyId === null ? "the terminal" : sessionName(ptyId)} was not sent`;

  /** Empties the queue and says `text` for it; false when nothing was held. */
  const sayDropped = (text: string): boolean => {
    const dropped = waiting.length;
    waiting.length = 0;
    waitedMs = 0;
    forgetWaitForLink();
    if (dropped === 0) return false;
    sayTerminalNotice(`pty:${ptyId}`, text, null);
    return true;
  };

  /**
   * The band line for typing another device's hold outlasted. It says the
   * refusal standing on the terminal, the one the cover over it says, and
   * lives exactly as long: two clocks would let the band say "Try again."
   * over a cover that says nothing, or the other way round. It goes once that
   * refusal stops being true: its hold is up, typing went through, or the
   * computer that held it went away (a quit, a relaunch).
   */
  let holdBand: { text: string; off: () => void } | null = null;
  const dropBand = (band: { text: string; off: () => void }, pty: number) => {
    if (holdBand === band) holdBand = null;
    band.off();
    unsayTerminalNotice(`pty:${pty}`, band.text);
  };
  const takeDownHoldBand = () => {
    if (ptyId === null) return;
    if (holdBand !== null) dropBand(holdBand, ptyId);
    clearHeldRefusal(ptyId);
  };
  const sayHoldBand = (refusal: string) => {
    takeDownHoldBand();
    if (ptyId === null) return;
    const pty = ptyId;
    const words = refusalText(refusal);
    if (!sayDropped(`${notSent()}. ${words}`)) return;
    const band = { text: `${notSent()}. ${words}`, off: () => {} };
    holdBand = band;
    band.off = onHeldRefusals(() => {
      if (holdBand !== band) return;
      const now = heldRefusal(pty);
      if (now === null) {
        dropBand(band, pty);
        return;
      }
      // A newer refusal on the same terminal: the band says it, unless the
      // person already dismissed the band.
      const text = `${notSent()}. ${now}`;
      if (text === band.text) return;
      if (!linkNotices().includes(band.text)) {
        dropBand(band, pty);
        return;
      }
      band.text = text;
      sayTerminalNotice(`pty:${pty}`, text, null);
    });
    standHeldRefusal(pty, refusal, words);
  };

  /**
   * The link is away, so the queue waits for it under the same declared bound
   * a desktop hold waits under. The bound is on the head keystroke's TOTAL
   * hold, not on this window: what it already spent waiting out a burst, or an
   * earlier absence, is spent. Without a declared bound the phone refuses to
   * wait at all rather than inventing one.
   */
  const waitForLink = () => {
    if (offline !== null) return;
    if (!limitKnown) {
      dropWaiting(
        "the link went away before the desktop said how long to hold typing",
      );
      return;
    }
    if (waitLimitMs === null) {
      dropWaiting(
        "the link went away, and the desktop sets no time to hold typing for",
      );
      return;
    }
    const limit = waitLimitMs;
    const away = () =>
      dropWaiting(
        `the link was away longer than the ${Math.round(limit / 1000)}s the desktop holds typing for`,
      );
    if (pastWaitLimit(waitedMs, limit)) {
      away();
      return;
    }
    offlineSince = Date.now();
    offline = setTimeout(
      () => {
        offline = null;
        offlineSince = null;
        away();
      },
      // One past the remainder: the hold is refused only once it PASSES the
      // limit, which is where the desktop refuses it too.
      limit - waitedMs + 1,
    );
  };

  /**
   * Charges the away-wait so far to the head keystroke and ends the window.
   * Only a queue that still holds something is charged: a window whose queue
   * drained under it — a write in flight when the link dropped lands anyway —
   * held nothing for the rest of its life.
   */
  const stopWaitingForLink = () => {
    if (offlineSince !== null && waiting.length > 0) {
      waitedMs += Date.now() - offlineSince;
    }
    forgetWaitForLink();
  };

  /**
   * Sends the oldest waiting chunk and nothing else until it lands, so a
   * burst reaches the shell in the order it was typed.
   */
  const flush = () => {
    if (sending || resend !== null || state !== "attached" || ptyId === null) {
      return;
    }
    const next = waiting[0];
    if (next === undefined) return;
    if (!linkLive) {
      waitForLink();
      return;
    }
    // The attach reply flushes whatever waited for it.
    if (!limitKnown) return;
    sending = true;
    invoke("pty_write", next, { headers: { "x-pty-id": String(ptyId) } }).then(
      () => {
        sending = false;
        waiting.shift();
        waitedMs = 0;
        // Typing went in, so no hold stands between this device and the shell.
        takeDownHoldBand();
        // The link may have gone away under this write, arming the clock over
        // a queue this shift just emptied. Nothing is held now, so the window
        // ends here rather than charging its remainder to the next keystroke.
        if (waiting.length === 0) forgetWaitForLink();
        flush();
      },
      (e: unknown) => {
        sending = false;
        // The link went away under the send; the bytes never reached a shell,
        // so they stay at the head of the queue for the link that comes back.
        if (!linkLive) {
          waitForLink();
          return;
        }
        const refusal = String(e);
        const wait = retryAfterMs(refusal);
        if (wait !== null && waitLimitMs === null) {
          waiting.length = 0;
          waitedMs = 0;
          notice(
            "the desktop sets no time to hold typing for, so this device will not guess how long to keep resending it",
          );
          emit("error", new ConnectionError("rejected", refusal));
          return;
        }
        if (
          wait !== null &&
          waitLimitMs !== null &&
          !pastWaitLimit(waitedMs + wait, waitLimitMs)
        ) {
          waitedMs += wait;
          resend = setTimeout(() => {
            resend = null;
            flush();
          }, wait);
          return;
        }
        if (wait !== null) {
          sayHoldBand(refusal);
          return;
        }
        waiting.length = 0;
        waitedMs = 0;
        // The computer no longer has this terminal. Raised alone: the pane
        // closes as any closed terminal's does, in its own words, never this
        // raw line (DL-686 item 2).
        if (isPtyGone(refusal)) {
          emit("error", new ConnectionError("rejected", refusal));
          return;
        }
        // Painted into the grid AND raised: a refusal that is not a wait
        // clears nothing by itself, so it must reach the user as an error.
        notice(`typing refused: ${refusal}`);
        emit("error", new ConnectionError("rejected", refusal));
      },
    );
  };

  /**
   * One attach over the link that is up now. A later link needs another: the
   * desktop keyed the old view on a connection that no longer exists, so its
   * channel died with the socket.
   */
  const startStream = () => {
    const gen = ++generation;
    const sessionId = ptyId;
    if (sessionId === null) return;
    setStreaming(false);
    let next = 0;
    let replaying = false;
    const replayNotices: string[] = [];
    const held = new Map<number, ChannelMessage | ChannelEnd>();
    const receive = (raw: ChannelMessage | ChannelEnd) => {
      if (state !== "attached" || gen !== generation) return;
      held.set(raw.index, raw);
      for (let r = held.get(next); r !== undefined; r = held.get(next)) {
        held.delete(next);
        next += 1;
        if ("end" in r) {
          // A dropped link ends the channel too; only a live one makes the end
          // mean the desktop session itself is gone.
          if (linkLive) end(ENDED);
          return;
        }
        const frame = toFrame(r.message);
        if (frame === null) {
          if (
            typeof r.message === "object" &&
            r.message !== null &&
            (r.message as { replay?: unknown }).replay === "sizes"
          ) {
            const warning = badReplaySize(r.message);
            if (replaying) replayNotices.push(warning);
            else notice(warning);
            continue;
          }
          fail(
            new ConnectionError(
              "protocol",
              `remote_pty_attach sent an unknown message: ${clean(JSON.stringify(r.message) ?? String(r.message))}`,
            ),
          );
          return;
        }
        if (frame.kind === "output" && frame.data.length > 0) drawn = true;
        // The first frame may overtake the attach's own reply.
        setStreaming(true);
        if (frame.kind === "replay-begin") replaying = true;
        emit("frame", frame);
        if (frame.kind === "replay-end") {
          replaying = false;
          for (const warning of replayNotices.splice(0)) notice(warning);
        }
      }
    };

    const callback = transformCallback<ChannelMessage | ChannelEnd>(receive);
    invoke("remote_pty_attach", {
      id: sessionId,
      device,
      onData: `${CHANNEL_PREFIX}${callback}`,
    }).then(
      (reply: unknown) => {
        if (gen !== generation) return;
        if (state === "attached" && linkLive) setStreaming(true);
        waitLimitMs = declaredWaitLimit(reply);
        limitKnown = true;
        // Without it this phone cannot tell its own hold from the other end's,
        // and would draw itself dimmed over its own typing.
        const connection = (reply as { connection?: unknown } | null)
          ?.connection;
        if (typeof connection === "number") rememberMyConnection(connection);
        // Whatever the phone typed while the link was away goes now.
        flush();
      },
      (e: unknown) => {
        if (gen !== generation) return;
        // A link that dropped mid-attach refuses everything; the next live one
        // attaches again, and that refusal is not the desktop's answer.
        if (!linkLive) return;
        const why = `desktop session ${sessionId} refused the attach: ${String(e)}`;
        // Painted into the grid as well as raised: a session the desktop closed
        // while the phone was away must never read as a terminal gone quiet.
        notice(why);
        fail(new ConnectionError("rejected", why));
      },
    );
  };

  const connection: RemoteConnection = {
    get state() {
      return state;
    },
    // Every desktop command the phone sends rides its native sealed link.
    transport: { kind: "native-sealed", insecure: false },
    on(type, fn) {
      listeners[type].add(fn);
      return () => {
        listeners[type].delete(fn);
      };
    },
    attach(sessionId) {
      if (state !== "authenticated") {
        throw new ConnectionError("state", `cannot attach in state ${state}`);
      }
      state = "attached";
      ptyId = sessionId;
      linkLive = linkStatus() !== "lost";
      offLink = onLinkStatus((status) => {
        if (state !== "attached") return;
        if (status !== "live") {
          linkLive = false;
          setStreaming(false);
          // The holder's computer went away with the link: a quit or a
          // relaunch ends every hold it kept.
          takeDownHoldBand();
          // The clock is the head keystroke's, so it starts where `flush`
          // starts it: when something is queued into an away link. An absence
          // with an empty queue held nothing, and charging it would spend the
          // next keystroke's whole bound before it was ever typed.
          if (waiting.length > 0) waitForLink();
          return;
        }
        if (linkLive) return;
        linkLive = true;
        stopWaitingForLink();
        startStream();
      });
      // The pty id is the old desktop's: under a new pairing the same number is
      // another machine's shell.
      offPairing = onPairingEnd(() => end(UNPAIRED));
      startStream();
    },
    sendInput(data) {
      if (state !== "attached" || ptyId === null) {
        throw new ConnectionError(
          "state",
          `cannot send input in state ${state}`,
        );
      }
      waiting.push(
        typeof data === "string" ? new TextEncoder().encode(data) : data,
      );
      flush();
    },
    close() {
      end({ kind: "normal", code: 1000, reason: "" });
    },
    get streaming() {
      return streaming;
    },
    get drawn() {
      return drawn;
    },
    onStreaming(fn) {
      streamingListeners.add(fn);
      return () => {
        streamingListeners.delete(fn);
      };
    },
  };

  return { connection };
}
