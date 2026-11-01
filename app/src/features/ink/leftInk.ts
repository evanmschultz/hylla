/**
 * What handwriting returned to a box that has gone. By then the person has
 * accepted the text and the pad has dropped the ink, so this is the only copy:
 * the shell keeps it in sight until the person closes it (`LeftInkAlerts`).
 */

import { create } from "zustand";

export interface LeftInk {
  id: number;
  /** The accepted words, to copy. */
  words?: string;
  /** What else the person must be told. */
  says?: string;
}

interface LeftInkStore {
  left: LeftInk[];
  close: (id: number) => void;
}

let nextId = 1;

export const useLeftInk = create<LeftInkStore>((set) => ({
  left: [],
  close: (id) => set((was) => ({ left: was.left.filter((l) => l.id !== id) })),
}));

export function leaveInk(ink: Omit<LeftInk, "id">): void {
  const id = nextId++;
  useLeftInk.setState((was) => ({ left: [...was.left, { ...ink, id }] }));
}
