/**
 * How much wants the reader, counted ONE way for every place that shows it:
 * the desktop's sidebar button, the phone's Terminals item and the rows of
 * the phone's terminal list. An agent waiting for input counts while it
 * waits; a notice counts until it is read. A notice that an agent is waiting
 * is that same wait, so it never adds a second count.
 */

import { useMemo } from "react";
import type { AgentNotification, AgentSession } from "../lib/types";
import { useAgentStore } from "./agentStore";

/** Notices about the board rather than about a terminal. */
export function isBoardNotice(n: AgentNotification): boolean {
  return n.kind === "question" || n.kind === "comment";
}

/**
 * A terminal's notice this page kept, whose tab number is one of this page's.
 * Another page's numbers name its own tabs, never these.
 */
function inTabHere(n: AgentNotification): boolean {
  return n.source === "terminal" && !n.elsewhere;
}

function unread(n: AgentNotification): boolean {
  return !n.read && n.kind !== "attention";
}

type Counted = {
  sessions: Record<number, AgentSession>;
  localAgent: { status: string } | null;
  notifications: readonly AgentNotification[];
};

/** Everything that wants the reader: agents waiting, and unread notices. */
export function attentionCount(s: Counted): number {
  const waiting =
    Object.values(s.sessions).filter((a) => a.status === "waiting").length +
    (s.localAgent?.status === "waiting" ? 1 : 0);
  return waiting + s.notifications.filter(unread).length;
}

/**
 * What wants the reader in the terminals: agents waiting there, and unread
 * notices from them. Board notices belong to the board's own count.
 */
export function terminalAttention(s: Counted): number {
  return attentionCount({
    ...s,
    notifications: s.notifications.filter((n) => !isBoardNotice(n)),
  });
}

/** One thing that wants the reader, named so a visit to it can be kept. */
export type NewsItem = {
  /** The same wait or notice keeps the same key; a new one gets its own. */
  key: string;
  /** The terminal tab it is in, or null when it is in none. */
  tabId: number | null;
};

/**
 * Each thing {@link terminalAttention} counts, one by one: so a place can say
 * what is new since the reader last went there, not just how much there is.
 */
export function terminalNewsItems(s: Counted): NewsItem[] {
  const out: NewsItem[] = [];
  for (const a of Object.values(s.sessions)) {
    if (a.status !== "waiting") continue;
    out.push({
      key: `wait:${a.tabId}:${a.leafId}:${a.attentionSince ?? a.lastActivityAt}`,
      tabId: a.tabId,
    });
  }
  if (s.localAgent?.status === "waiting") {
    out.push({ key: "wait:local", tabId: null });
  }
  for (const n of s.notifications) {
    if (isBoardNotice(n) || !unread(n)) continue;
    out.push({
      key: `notice:${n.id}`,
      tabId: inTabHere(n) ? n.tabId : null,
    });
  }
  return out;
}

/** The same count, per terminal tab. A tab with nothing is left out. */
export function attentionByTab(
  s: Pick<Counted, "sessions" | "notifications">,
): ReadonlyMap<number, number> {
  const out = new Map<number, number>();
  const add = (tabId: number) => out.set(tabId, (out.get(tabId) ?? 0) + 1);
  for (const a of Object.values(s.sessions)) {
    if (a.status === "waiting") add(a.tabId);
  }
  for (const n of s.notifications) {
    if (inTabHere(n) && !isBoardNotice(n) && unread(n)) add(n.tabId);
  }
  return out;
}

/** {@link attentionCount}, kept current. */
export function useAgentAttention(): number {
  return useAgentStore(attentionCount);
}

/** {@link terminalAttention}, kept current. */
export function useTerminalAttention(): number {
  return useAgentStore(terminalAttention);
}

/** {@link attentionByTab}, kept current. */
export function useAttentionByTab(): ReadonlyMap<number, number> {
  const sessions = useAgentStore((s) => s.sessions);
  const notifications = useAgentStore((s) => s.notifications);
  return useMemo(
    () => attentionByTab({ sessions, notifications }),
    [sessions, notifications],
  );
}
