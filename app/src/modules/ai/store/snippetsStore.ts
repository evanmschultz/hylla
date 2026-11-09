import { emit, listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import {
  loadSnippets,
  newSnippetId,
  type Snippet,
  saveSnippets,
} from "../lib/snippets";

const CHANGED_EVENT = "hylla://ai-snippets-changed";

/** Why a write was refused; `undefined` means it went ahead. */
export type WriteRefusal = string | undefined;

/**
 * A refusal before the write is known at once; a save is known only when the
 * desktop answers, so the caller awaits it before it calls the edit kept.
 */
export type WriteOutcome = WriteRefusal | Promise<WriteRefusal>;

const NOT_LOADED = "Snippets have not loaded, so nothing was saved.";
const NOT_SAVED = "Your snippets were not saved.";

type State = {
  /** True only once the stored list is in memory. Writes wait for it. */
  hydrated: boolean;
  /** Why the last load failed, in plain words; `null` when it did not. */
  error: string | null;
  /** Why the last save failed, in plain words; `null` when it did not. */
  saveError: string | null;
  snippets: Snippet[];
  /** Resolves when the load ends, failed or not: a failure is in `error`. */
  hydrate: () => Promise<void>;
  upsert: (snippet: Snippet) => WriteOutcome;
  remove: (id: string) => WriteOutcome;
};

/**
 * The list is stored whole, so a write built before the load ends would
 * replace every stored snippet. One load at a time; a failed one is cleared so
 * the next hydrate tries again.
 */
let pending: Promise<void> | null = null;
/** One listener per window, however many loads it takes to succeed. */
let listening = false;
/**
 * The list the desktop last confirmed it holds. A failed save rolls back to
 * it, so the screen never shows an edit that is gone at restart.
 */
let saved: Snippet[] = [];

function reasonOf(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return String(err);
}

export const useSnippetsStore = create<State>((set, get) => {
  const write = (next: Snippet[]): Promise<WriteRefusal> => {
    set({ snippets: next });
    return saveSnippets(next).then(
      () => {
        saved = next;
        set({ saveError: null });
        void emit(CHANGED_EVENT);
        return undefined;
      },
      (err: unknown) => {
        const reason = `${NOT_SAVED} ${reasonOf(err)}`;
        // A later write already replaced this list and answers for itself.
        if (get().snippets === next) set({ snippets: saved });
        set({ saveError: reason });
        return reason;
      },
    );
  };

  return {
    hydrated: false,
    error: null,
    saveError: null,
    snippets: [],
    hydrate: () => {
      if (get().hydrated) return Promise.resolve();
      if (pending) return pending;
      pending = loadSnippets().then(
        (snippets) => {
          saved = snippets;
          set({ snippets, hydrated: true, error: null });
          pending = null;
          if (listening) return;
          listening = true;
          void listen(CHANGED_EVENT, () => {
            loadSnippets().then(
              (fresh) => {
                saved = fresh;
                set({ snippets: fresh, hydrated: true, error: null });
              },
              // Another window changed the list and this one could not read
              // it: a write now would undo that change, so writes stop until
              // a load succeeds.
              (err: unknown) => set({ hydrated: false, error: reasonOf(err) }),
            );
          });
        },
        (err: unknown) => {
          set({ hydrated: false, error: reasonOf(err) });
          pending = null;
        },
      );
      return pending;
    },
    upsert: (snippet) => {
      if (!get().hydrated) return NOT_LOADED;
      const list = get().snippets;
      const idx = list.findIndex((s) => s.id === snippet.id);
      const next =
        idx === -1
          ? [...list, snippet]
          : list.map((s) => (s.id === snippet.id ? snippet : s));
      return write(next);
    },
    remove: (id) => {
      if (!get().hydrated) return NOT_LOADED;
      return write(get().snippets.filter((s) => s.id !== id));
    },
  };
});

export { newSnippetId };
