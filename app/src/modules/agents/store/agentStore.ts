import {
  linkStatus,
  onLinkStatus,
  onPairingEnd,
} from "@/lib/remote/linkStatus";
import { isLinkFailure, neverSent } from "@/mobile/ipc/routes";
import { toast } from "sonner";
import { create } from "zustand";
import {
  type BellNotice,
  bellAdd,
  bellClear,
  bellList,
  bellRead,
  PAGE_ORIGIN,
} from "../lib/bellApi";
import { BELL_KEPT_KEY, forgetKeptBellChanges } from "../lib/bellKept";
import type {
  AgentNotification,
  AgentSession,
  AgentStatus,
} from "../lib/types";

/*
 * The bell's notices are kept by the desktop in work.db (`src-tauri/src/bell.rs`)
 * and every page shows that one list. A change shows at once here, then is
 * written; the writes go one after another, so a clear never reaches the
 * desktop before the notice it clears.
 */

let writes: Promise<unknown> = Promise.resolve();

/** Changes shown here and not yet written: a list read meanwhile keeps them. */
const unsaved = new Map<string, AgentNotification>();
const uncleared = new Set<string>();
const unread = new Set<string>();

/** Resolves once every change made so far has been written, or has failed. */
export function bellSettled(): Promise<void> {
  return writes.then(() => {});
}

function reason(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * What the person reads when the desktop itself failed. Its own words can be
 * an OS error chain, so they go to the console log beside this, never to the
 * toast.
 */
const DESKTOP_FAILED = "Something went wrong on your computer. Try again soon.";

/**
 * The computer's list does not let this device use the bell: nothing went
 * wrong on it, its owner has not allowed it, or it is older than this app.
 * The link carries only the words of `dispatch` in
 * `src-tauri/src/modules/remote/rpc.rs` ("is not declared", or "is declared
 * … but is not yet remotable"), held to the desktop's by `desktopContract`.
 */
function barred(e: unknown): boolean {
  return /^"hylla_bell_[a-z]+" is /.test(reason(e));
}

/**
 * When a write the phone's link failed under may go again. `always`: the
 * desktop passes over an id it already read or cleared (`notices_read`,
 * `notices_clear` in `crates/hylla-work/src/notice.rs`), so a second send
 * changes nothing a first one did. `unsent`: the desktop refuses a notice id it
 * already keeps, so an add goes again only when it never left the phone.
 */
type Resend = "always" | "unsent";

/** A change as it is kept on this device while it waits for the link. */
type Change =
  | { kind: "read"; ids: string[] }
  | { kind: "clear"; ids: string[] }
  | { kind: "add"; note: AgentNotification };

type Write = {
  key: string;
  change: Change;
  what: string;
  run: () => Promise<unknown>;
  done: () => void;
  resend: Resend;
  /** The pairing it was made under, counted by `pairingsEnded`. */
  pairing: number;
};

/**
 * Counts the pairings that ended. A write made under an earlier count is
 * the old computer's: it is not sent, and nothing it answers is kept.
 */
let pairingsEnded = 0;

/** Writes the link failed under, oldest first, sent again once it is live. */
let held: Write[] = [];

/*
 * iOS often kills an app in the background, which is when its link drops, so
 * a change held for the link is also kept in this device's `localStorage` until
 * it lands. A relaunch sends it on the next live link instead of dropping it.
 */
const KEPT_KEY = BELL_KEPT_KEY;
const NOT_KEPT_ID = "bell-unsent-not-kept";
const kept = new Map<string, Change>();

function storage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

function saveKept(): void {
  try {
    const store = storage();
    if (store === null) throw new Error("this device has no local storage");
    if (kept.size === 0) store.removeItem(KEPT_KEY);
    else {
      store.setItem(
        KEPT_KEY,
        JSON.stringify([...kept].map(([key, change]) => ({ key, change }))),
      );
    }
  } catch (e) {
    if (kept.size === 0) return;
    console.error("[hylla] bell: a change could not be kept:", reason(e));
    toast.error("A notification change is not saved on this device yet.", {
      id: NOT_KEPT_ID,
      description:
        "If Hylla closes before your computer is back, the change is lost.",
    });
  }
}

function keep(w: Write): void {
  kept.set(w.key, w.change);
  saveKept();
}

function forget(w: Write): void {
  if (kept.delete(w.key)) saveKept();
}

function addArgs(note: AgentNotification) {
  return {
    id: note.id,
    source: note.source,
    agent: note.agent,
    kind: note.kind,
    tabId: note.tabId,
    leafId: note.leafId,
    session: note.session ?? null,
    title: note.title ?? null,
    questionId: note.questionId ?? null,
    origin: PAGE_ORIGIN,
    read: note.read,
  };
}

/** The write that sends `change`, and what it settles once it lands. */
function writeOf(change: Change, key: string = crypto.randomUUID()): Write {
  const pairing = pairingsEnded;
  switch (change.kind) {
    case "add": {
      const note = change.note;
      return {
        key,
        change,
        what: "saved",
        run: () => bellAdd(addArgs(note)),
        done: () => unsaved.delete(note.id),
        resend: "unsent",
        pairing,
      };
    }
    case "read":
      return {
        key,
        change,
        what: "marked read",
        run: () => bellRead(change.ids),
        done: () => {
          for (const id of change.ids) unread.delete(id);
        },
        resend: "always",
        pairing,
      };
    case "clear":
      return {
        key,
        change,
        what: "cleared",
        run: () => bellClear(change.ids),
        done: () => {
          for (const id of change.ids) uncleared.delete(id);
        },
        resend: "always",
        pairing,
      };
  }
}

function isChange(v: unknown): v is Change {
  const c = v as { kind?: unknown; ids?: unknown; note?: unknown } | null;
  if (c === null || typeof c !== "object") return false;
  if (c.kind === "read" || c.kind === "clear") {
    return Array.isArray(c.ids) && c.ids.every((id) => typeof id === "string");
  }
  const note = c.note as { id?: unknown } | null | undefined;
  return c.kind === "add" && typeof note?.id === "string";
}

/** What an earlier run of the app held for the link, shown and held again. */
function restore(): void {
  let raw: string | null;
  try {
    raw = storage()?.getItem(KEPT_KEY) ?? null;
  } catch {
    raw = null;
  }
  if (raw === null) return;
  try {
    const value: unknown = JSON.parse(raw);
    if (!Array.isArray(value)) throw new Error("it is not a list of changes");
    for (const entry of value) {
      const { key, change } = (entry ?? {}) as {
        key?: unknown;
        change?: unknown;
      };
      if (typeof key !== "string" || !isChange(change)) {
        throw new Error(`a change reads ${JSON.stringify(entry)}`);
      }
      kept.set(key, change);
    }
  } catch (e) {
    kept.clear();
    held = [];
    console.error("[hylla] bell: kept changes could not be read:", reason(e));
    queueMicrotask(() =>
      toast.error("A notification change you made was not saved.", {
        description: "Hylla closed before your computer was back.",
      }),
    );
    saveKept();
    return;
  }
  for (const [key, change] of kept) {
    if (change.kind === "read") for (const id of change.ids) unread.add(id);
    if (change.kind === "clear") for (const id of change.ids) uncleared.add(id);
    if (change.kind === "add") unsaved.set(change.note.id, change.note);
    held.push(writeOf(change, key));
  }
}

function write(change: Change): void {
  queue(writeOf(change));
}

function queue(w: Write): void {
  const ended = () => w.pairing !== pairingsEnded;
  const run = () => (ended() ? undefined : w.run());
  writes = writes.then(run).then(
    () => {
      if (ended()) return;
      w.done();
      forget(w);
      // A change that went through is the computer allowing changes now.
      if (useAgentStore.getState().notificationChangesBarred) {
        useAgentStore.setState({ notificationChangesBarred: false });
      }
    },
    (e: unknown) => {
      if (ended()) return;
      if (isLinkFailure(e) && (w.resend === "always" || neverSent(e))) {
        // Still shown as the person left it: `done` runs once it lands.
        console.warn(
          `[hylla] bell: notices not ${w.what} yet; sent again when the link is back:`,
          reason(e),
        );
        held.push(w);
        keep(w);
        return;
      }
      w.done();
      forget(w);
      failed(w, e);
    },
  );
}

function failed(w: Write, e: unknown): void {
  if (isLinkFailure(e)) {
    console.error(
      `[hylla] bell: the link dropped while notices were being ${w.what}:`,
      reason(e),
    );
    toast.error("A notification may not have been saved.", {
      description:
        "The link to your computer dropped while it was being saved. The bell shows what your computer kept.",
    });
    return;
  }
  if (barred(e)) {
    console.warn(
      `[hylla] bell: notices not ${w.what}; this device is not allowed to:`,
      reason(e),
    );
    // The computer never kept this change, so the bell shows what it keeps,
    // and says why where the notices are: the owner's choice, not an error.
    const { change } = w;
    useAgentStore.setState((s) => ({
      notificationChangesBarred: true,
      notifications:
        change.kind === "add"
          ? s.notifications.filter((n) => n.id !== change.note.id)
          : s.notifications,
    }));
    void useAgentStore.getState().loadNotifications();
    return;
  }
  console.error(`[hylla] bell: notices could not be ${w.what}:`, reason(e));
  toast.error(`Your notifications could not be ${w.what}.`, {
    description: DESKTOP_FAILED,
  });
  // What shows must be what is kept.
  void useAgentStore.getState().loadNotifications();
}

// Each live link sends what the last one failed under, once, in the order the
// person made the changes, so a clear never lands before the notice it clears.
function sendHeld(): void {
  if (held.length === 0) return;
  const again = held;
  held = [];
  for (const w of again) queue(w);
}

onLinkStatus((status) => {
  if (status === "live") sendHeld();
});

restore();
if (linkStatus() === "live") sendHeld();

function shown(b: BellNotice): AgentNotification {
  const here = b.origin === PAGE_ORIGIN;
  return {
    id: b.id,
    source: b.source,
    agent: b.agent,
    kind: b.kind,
    tabId: here ? b.tabId : 0,
    leafId: here ? b.leafId : 0,
    at: Date.parse(b.at),
    read: b.read || unread.has(b.id),
    title: b.title ?? undefined,
    questionId: b.questionId ?? undefined,
    session: b.session,
    shellPid: b.shellPid,
    ...(here ? {} : { elsewhere: true }),
  };
}

/** Only the newest list read is shown, whichever answer comes back last. */
let reading = 0;

type AgentStoreState = {
  sessions: Record<number, AgentSession>;
  notifications: AgentNotification[];
  /**
   * The computer's list does not let this device use the bell, as its last
   * answer said; the bell says so where the list would be.
   */
  notificationsBarred: boolean;
  /**
   * The computer's list refused a change this device made to the bell. Kept
   * through later reads, which the list may still allow, until a change goes
   * through: a notice that came and went must leave a reason behind.
   */
  notificationChangesBarred: boolean;
  start: (leafId: number, tabId: number, agent: string) => void;
  setStatus: (leafId: number, status: AgentStatus) => void;
  finish: (leafId: number) => void;
  /**
   * True the first time a waiting session asks for the person, and false for
   * every repeat until its state changes: one wait is one notice.
   */
  claimAttention: (leafId: number) => boolean;
  /**
   * True the first time a waiting session's replayed wait asks for its bell
   * row, and false for every repeat or a wait already told. It leaves the
   * wait unclaimed: the agent's first live ask is still told.
   */
  claimReplayedBell: (leafId: number) => boolean;
  /** The wait ended without a status change (a turn finished). */
  releaseAttention: (leafId: number) => void;
  /** `read`: the person was already looking at what it is about. */
  pushNotification: (
    n: Omit<AgentNotification, "id" | "at" | "read" | "elsewhere"> & {
      read?: boolean;
    },
  ) => void;
  /** Shows the notices the desktop keeps. */
  loadNotifications: () => Promise<void>;
  markAllRead: () => void;
  /** The person opened this terminal tab: what it said is now read. */
  markTabRead: (tabId: number) => void;
  /** Takes out every notice shown: the bell's Clear all. */
  clearNotifications: () => void;
  /** Takes one notice out of the bell: the person opened it. */
  dismissNotification: (id: string) => void;
  /** Takes out every notice about these questions. */
  dropQuestionNotifications: (questionIds: readonly string[]) => void;
};

function withAttention(
  sessions: Record<number, AgentSession>,
  leafId: number,
  noticed: boolean,
): Record<number, AgentSession> {
  const prev = sessions[leafId];
  return { ...sessions, [leafId]: { ...prev, attentionNoticed: noticed } };
}

export const useAgentStore = create<AgentStoreState>((set, get) => ({
  sessions: {},
  notifications: [],
  notificationsBarred: false,
  notificationChangesBarred: false,

  start: (leafId, tabId, agent) =>
    set((s) => {
      const now = Date.now();
      return {
        sessions: {
          ...s.sessions,
          [leafId]: {
            leafId,
            tabId,
            agent,
            status: "working",
            startedAt: now,
            lastActivityAt: now,
            attentionSince: null,
          },
        },
      };
    }),

  setStatus: (leafId, status) =>
    set((s) => {
      const prev = s.sessions[leafId];
      if (!prev || prev.status === status) return s;
      const now = Date.now();
      return {
        sessions: {
          ...s.sessions,
          [leafId]: {
            ...prev,
            status,
            lastActivityAt: now,
            attentionSince: status === "waiting" ? now : null,
            attentionNoticed: false,
            attentionBelled: false,
          },
        },
      };
    }),

  claimAttention: (leafId) => {
    const s = get().sessions[leafId];
    if (s?.status !== "waiting" || s.attentionNoticed) return false;
    set((st) => ({ sessions: withAttention(st.sessions, leafId, true) }));
    return true;
  },

  claimReplayedBell: (leafId) => {
    const s = get().sessions[leafId];
    if (s?.status !== "waiting" || s.attentionNoticed || s.attentionBelled) {
      return false;
    }
    set((st) => ({
      sessions: {
        ...st.sessions,
        [leafId]: { ...st.sessions[leafId], attentionBelled: true },
      },
    }));
    return true;
  },

  releaseAttention: (leafId) => {
    if (!get().sessions[leafId]?.attentionNoticed) return;
    set((st) => ({ sessions: withAttention(st.sessions, leafId, false) }));
  },

  finish: (leafId) =>
    set((s) => {
      if (!s.sessions[leafId]) return s;
      const next = { ...s.sessions };
      delete next[leafId];
      return { sessions: next };
    }),

  pushNotification: (n) => {
    const note: AgentNotification = {
      ...n,
      id: crypto.randomUUID(),
      at: Date.now(),
      read: n.read ?? false,
    };
    unsaved.set(note.id, note);
    set((s) => ({ notifications: [note, ...s.notifications] }));
    write({ kind: "add", note });
  },

  loadNotifications: async () => {
    const mine = ++reading;
    let kept: BellNotice[];
    try {
      kept = await bellList();
      if (!Array.isArray(kept)) {
        throw new Error(`the desktop answered ${JSON.stringify(kept)}`);
      }
    } catch (e) {
      // The phone's link is away or coming back: its banner says so, and the
      // list is read again once the link is live (`BellBridge`).
      if (isLinkFailure(e)) {
        console.warn(
          "[hylla] bell: notices not read; read again when the link is back:",
          reason(e),
        );
        return;
      }
      if (barred(e)) {
        console.warn(
          "[hylla] bell: notices not read; this device is not allowed to:",
          reason(e),
        );
        if (mine === reading) set({ notificationsBarred: true });
        return;
      }
      console.error("[hylla] bell: notices could not be loaded:", reason(e));
      toast.error("Your notifications could not be loaded.", {
        description: DESKTOP_FAILED,
      });
      return;
    }
    if (mine !== reading) return;
    const listed = kept.filter((b) => !uncleared.has(b.id)).map(shown);
    const known = new Set(listed.map((n) => n.id));
    const waiting = [...unsaved.values()]
      .filter((n) => !known.has(n.id) && !uncleared.has(n.id))
      .map((n) => (unread.has(n.id) ? { ...n, read: true } : n));
    set({
      notifications: [...waiting, ...listed].sort((a, b) => b.at - a.at),
      notificationsBarred: false,
    });
  },

  markAllRead: () => {
    const ids = get()
      .notifications.filter((n) => !n.read)
      .map((n) => n.id);
    markRead(ids);
  },

  markTabRead: (tabId) => {
    // A board notice is read on the board, never by looking at a terminal.
    const ids = get()
      .notifications.filter(
        (n) =>
          n.source === "terminal" &&
          n.tabId === tabId &&
          !n.elsewhere &&
          !n.read &&
          n.kind !== "question" &&
          n.kind !== "comment",
      )
      .map((n) => n.id);
    markRead(ids);
  },

  clearNotifications: () => clear(get().notifications.map((n) => n.id)),

  dismissNotification: (id) => clear([id]),

  dropQuestionNotifications: (questionIds) => {
    if (questionIds.length === 0) return;
    const drop = new Set(questionIds);
    clear(
      get()
        .notifications.filter(
          (n) => n.questionId !== undefined && drop.has(n.questionId),
        )
        .map((n) => n.id),
    );
  },
}));

/**
 * The bell's notices, the changes waiting for the link and what each names
 * were the paired computer's; they go with the pairing. A write on its way
 * as it ends keeps nothing, and a list read then shows nothing.
 */
function forgetPairedBell(): void {
  pairingsEnded += 1;
  reading += 1;
  held = [];
  kept.clear();
  unsaved.clear();
  uncleared.clear();
  unread.clear();
  forgetKeptBellChanges();
  useAgentStore.setState({
    sessions: {},
    notifications: [],
    notificationsBarred: false,
    notificationChangesBarred: false,
  });
}
onPairingEnd(forgetPairedBell);

/** Shows `ids` read at once, then writes it. */
function markRead(ids: string[]): void {
  if (ids.length === 0) return;
  const these = new Set(ids);
  for (const id of ids) unread.add(id);
  useAgentStore.setState((s) => ({
    notifications: s.notifications.map((n) =>
      these.has(n.id) ? { ...n, read: true } : n,
    ),
  }));
  write({ kind: "read", ids });
}

/** Takes `ids` out at once, then writes it. */
function clear(ids: string[]): void {
  if (ids.length === 0) return;
  const these = new Set(ids);
  for (const id of ids) uncleared.add(id);
  useAgentStore.setState((s) => ({
    notifications: s.notifications.filter((n) => !these.has(n.id)),
  }));
  write({ kind: "clear", ids });
}

/** The tab/leaf of the agent that most recently entered the waiting state, for
 *  the keyboard jump-to-attention shortcut. Null when none is waiting. */
export function nextAttentionTarget(): {
  tabId: number;
  leafId: number;
} | null {
  const waiting = Object.values(useAgentStore.getState().sessions)
    .filter((s) => s.status === "waiting")
    .sort((a, b) => (b.attentionSince ?? 0) - (a.attentionSince ?? 0));
  const t = waiting[0];
  return t ? { tabId: t.tabId, leafId: t.leafId } : null;
}
