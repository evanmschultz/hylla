import type { PhoneArea } from "./PhoneTabBar";

type TabLike = { id: number; kind: string };

/** Which tab-bar area an open tab belongs to. */
export function phoneAreaOf(tab: TabLike | undefined): PhoneArea | null {
  switch (tab?.kind) {
    case "kanban":
      return "board";
    case "graph":
      return "graph";
    case "terminal":
      return "terminals";
    default:
      return null;
  }
}

/**
 * What a tap on Terminals does. From elsewhere it goes back to the terminal
 * last used, which is what a reader coming from the board almost always wants.
 * Tapped again on a terminal, or with no terminal open, it lists them all:
 * iOS's own tab bar goes to a section's top on a second tap the same way.
 */
export function terminalToShow(
  tabs: readonly TabLike[],
  activeId: number,
  lastTerminal: number | null,
): { kind: "tab"; id: number } | { kind: "list" } {
  const terminals = tabs.filter((t) => t.kind === "terminal");
  if (terminals.some((t) => t.id === activeId)) return { kind: "list" };
  const last = terminals.find((t) => t.id === lastTerminal) ?? terminals[0];
  return last ? { kind: "tab", id: last.id } : { kind: "list" };
}
