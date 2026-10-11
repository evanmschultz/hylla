/**
 * Whether the phone's Terminals item wears its dot (DL-612): something wants
 * the reader in a terminal that the reader has not gone to since it came.
 *
 * Going there clears it: opening the terminal list or the "Which terminal?"
 * sheet clears everything they show, and being on a terminal clears what is
 * in that terminal. What arrives later is new again; a wait that ends and
 * comes again is a new wait. Held for this session only, so a relaunch
 * shows what still wants the reader, as the board's own item does
 * (`boardNews.ts`).
 *
 * The counts themselves are unchanged (`attention.ts`): the terminal rows
 * still say how much is in each.
 */

import { useAgentStore } from "@/modules/agents/store/agentStore";
import {
  type NewsItem,
  terminalNewsItems,
} from "@/modules/agents/store/attention";
import { useEffect, useMemo, useSyncExternalStore } from "react";

let visited: ReadonlySet<string> = new Set();
const listeners = new Set<() => void>();

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

function visitedNow(): ReadonlySet<string> {
  return visited;
}

function setVisited(next: ReadonlySet<string>): void {
  visited = next;
  for (const fn of listeners) fn();
}

/** Forgets every visit, as a new session starts with none. */
export function forgetTerminalVisits(): void {
  if (visited.size > 0) setVisited(new Set());
}

/** Where the reader is, as far as the terminals go. */
export type TerminalsVisit = {
  /** The list or the sheet of terminals is open: every terminal is seen. */
  listShown: boolean;
  /** The terminal tab on screen, or null for any other screen. */
  onTab: number | null;
};

function seenThere(item: NewsItem, at: TerminalsVisit): boolean {
  return at.listShown || (item.tabId !== null && item.tabId === at.onTab);
}

/**
 * Whether the Terminals item wears its dot, kept current.
 *
 * @param at where the reader is now; what is shown there is never new
 */
export function useTerminalNews(at: TerminalsVisit): boolean {
  const sessions = useAgentStore((s) => s.sessions);
  const localAgent = useAgentStore((s) => s.localAgent);
  const notifications = useAgentStore((s) => s.notifications);
  const items = useMemo(
    () => terminalNewsItems({ sessions, localAgent, notifications }),
    [sessions, localAgent, notifications],
  );
  const seen = useSyncExternalStore(subscribe, visitedNow);
  const { listShown, onTab } = at;
  useEffect(() => {
    const now = new Set(items.map((i) => i.key));
    // A visit is kept only while what it saw is still there, so the same
    // wait or notice coming back later is new again.
    const next = new Set([...visited].filter((k) => now.has(k)));
    for (const i of items) {
      if (seenThere(i, { listShown, onTab })) next.add(i.key);
    }
    if (next.size !== visited.size || [...next].some((k) => !visited.has(k))) {
      setVisited(next);
    }
  }, [items, listShown, onTab]);
  return items.some(
    (i) => !seen.has(i.key) && !seenThere(i, { listShown, onTab }),
  );
}
