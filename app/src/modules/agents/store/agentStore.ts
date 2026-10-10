import { create } from "zustand";
import type {
  AgentNotification,
  AgentSession,
  AgentStatus,
  LocalAgentState,
} from "../lib/types";

const MAX_NOTIFICATIONS = 50;

let notifSeq = 0;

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
    n: Omit<AgentNotification, "id" | "at" | "read"> & { read?: boolean },
  ) => void;
  markAllRead: () => void;
  /** The person opened this terminal tab: what it said is now read. */
  markTabRead: (tabId: number) => void;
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

  pushNotification: (n) =>
    set((s) => ({
      notifications: [
        { ...n, id: `n${++notifSeq}`, at: Date.now(), read: n.read ?? false },
        ...s.notifications,
      ].slice(0, MAX_NOTIFICATIONS),
    })),

  markAllRead: () =>
    set((s) => {
      if (!s.notifications.some((n) => !n.read)) return s;
      return {
        notifications: s.notifications.map((n) => ({ ...n, read: true })),
      };
    }),

  markTabRead: (tabId) =>
    set((s) => {
      // A board notice is read on the board, never by looking at a terminal.
      const mine = (n: AgentNotification) =>
        n.source === "terminal" &&
        n.tabId === tabId &&
        !n.read &&
        n.kind !== "question" &&
        n.kind !== "comment";
      if (!s.notifications.some(mine)) return s;
      return {
        notifications: s.notifications.map((n) =>
          mine(n) ? { ...n, read: true } : n,
        ),
      };
    }),

  clearNotifications: () => set({ notifications: [] }),

  dismissNotification: (id) =>
    set((s) => {
      const left = s.notifications.filter((n) => n.id !== id);
      return left.length === s.notifications.length
        ? s
        : { notifications: left };
    }),

  dropQuestionNotifications: (questionIds) =>
    set((s) => {
      if (questionIds.length === 0) return s;
      const drop = new Set(questionIds);
      const left = s.notifications.filter(
        (n) => n.questionId === undefined || !drop.has(n.questionId),
      );
      return left.length === s.notifications.length
        ? s
        : { notifications: left };
    }),
}));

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
