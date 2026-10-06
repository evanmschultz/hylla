/**
 * The folder the person is working in: the terminal they work in, or the one
 * they last worked in, as the file explorer shows it, set by the app shell. A
 * new attachment made away from a terminal, such as one added to a card,
 * belongs to that folder's project, the same one Compose saves into.
 *
 * `null` until the shell knows one, and in a page with no shell.
 */

import { create } from "zustand";

interface WorkingFolder {
  folder: string | null;
  set: (folder: string | null) => void;
}

export const useWorkingFolder = create<WorkingFolder>((set) => ({
  folder: null,
  set: (folder) => set({ folder }),
}));
