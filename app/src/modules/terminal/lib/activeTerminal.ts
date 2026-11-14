import type { Tab } from "@/modules/tabs";
import { type RefObject, useEffect, useRef } from "react";
import type { TerminalPaneHandle } from "../TerminalPane";

type Write = (text: string) => boolean;

const NO_TERMINAL: Write = () => false;
let write: Write = NO_TERMINAL;

/**
 * Types `text` into the active tab's focused terminal pane and focuses it.
 * False when the active tab is not a terminal or its pane is not drawn.
 */
export function writeToActiveTerminal(text: string): boolean {
  return write(text);
}

/**
 * Lets `writeToActiveTerminal` reach the app's terminals. It reads the tabs
 * through a ref, so it is set once rather than on every tab change.
 */
export function useActiveTerminalWriter(
  activeId: number,
  tabs: Tab[],
  terminalRefs: RefObject<Map<number, TerminalPaneHandle>>,
): void {
  const latest = useRef({ activeId, tabs });
  latest.current = { activeId, tabs };

  useEffect(() => {
    write = (text) => {
      const { activeId, tabs } = latest.current;
      const tab = tabs.find((t) => t.id === activeId);
      if (tab?.kind !== "terminal") return false;
      const term = terminalRefs.current.get(tab.activeLeafId);
      if (!term) return false;
      term.write(text);
      term.focus();
      return true;
    };
    return () => {
      write = NO_TERMINAL;
    };
  }, [terminalRefs]);
}
