import { useAgentStore } from "./agentStore";

/**
 * How many agents want the reader: those waiting, plus finished runs not yet
 * seen. One count, read by the bell and by the phone's Terminals item.
 */
export function useAgentAttention(): number {
  const sessions = useAgentStore((s) => s.sessions);
  const localAgent = useAgentStore((s) => s.localAgent);
  const notifications = useAgentStore((s) => s.notifications);
  const waiting =
    Object.values(sessions).filter((s) => s.status === "waiting").length +
    (localAgent?.status === "waiting" ? 1 : 0);
  // attention maps to an active waiting session, so only completed events add
  // to the count to avoid double-counting.
  const unreadDone = notifications.filter(
    (n) => !n.read && n.kind !== "attention",
  ).length;
  return waiting + unreadDone;
}
