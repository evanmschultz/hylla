/**
 * Options a reader chose on the prototype board. Held in memory only: the
 * prototype writes nothing to the plan, the board or the browser, so the note
 * under Choose can say exactly where a choice lives.
 */

import { useState } from "react";

export interface Choice {
  node: string;
  option: string;
  at: string;
}

/** Said under a chosen option, and true of `useChoices`. */
export const CHOICE_NOTE =
  "Held in this window's memory only: a reload forgets it, and nothing is written to the plan or the board.";

export function useChoices(now: () => Date = () => new Date()) {
  const [choices, setChoices] = useState<readonly Choice[]>([]);
  const record = (node: string, option: string) =>
    setChoices((c) => [...c, { node, option, at: now().toISOString() }]);
  return { choices, record };
}
