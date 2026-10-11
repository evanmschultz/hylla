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
import type {
  AgentNotification,
  AgentSession,
  AgentStatus,
  LocalAgentState,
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

function write(
  what: string,
  run: () => Promise<unknown>,
  done: () => void,
): void {
  writes = writes.then(run).then(done, (e: unknown) => {
    done();
    const why = e instanceof Error ? e.message : String(e);
    console.error(`[hylla] bell: notices could not be ${what}:`, why);
    toast.error(`Your notifications could not be ${what}.`, {
      description: why,
    });
    // What shows must be what is kept.
    void useAgentStore.getState().loadNotifications();
  });
}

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
  localAgent: LocalAgentState;
  notifications: AgentNotification[];
  start: (leafId: number, tabId: number, agent: string) => void;
  setStatus: (leafId: number, status: AgentStatus) => void;
  finish: (leafId: number) => void;
  setLocalAgent: (state: LocalAgentState) => void;
  /**
   * True the first time a waiting session asks for the person, and false for
   * every repeat until its state changes: one wait is one notice.
   */
  claimAttention: (leafId: number) => boolean;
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
  localAgent: null,
  notifications: [],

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

  setLocalAgent: (state) =>
    set((s) => {
      const a = s.localAgent;
      if (a === state) return s;
      if (a && state && a.status === state.status && a.agent === state.agent) {
        return s;
      }
      return { localAgent: state };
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
    write(
      "saved",
      () =>
        bellAdd({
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
        }),
      () => unsaved.delete(note.id),
    );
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
      const why = e instanceof Error ? e.message : String(e);
      console.error("[hylla] bell: notices could not be loaded:", why);
      toast.error("Your notifications could not be loaded.", {
        description: why,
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
  write(
    "marked read",
    () => bellRead(ids),
    () => {
      for (const id of ids) unread.delete(id);
    },
  );
}

/** Takes `ids` out at once, then writes it. */
function clear(ids: string[]): void {
  if (ids.length === 0) return;
  const these = new Set(ids);
  for (const id of ids) uncleared.add(id);
  useAgentStore.setState((s) => ({
    notifications: s.notifications.filter((n) => !these.has(n.id)),
  }));
  write(
    "cleared",
    () => bellClear(ids),
    () => {
      for (const id of ids) uncleared.delete(id);
    },
  );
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
