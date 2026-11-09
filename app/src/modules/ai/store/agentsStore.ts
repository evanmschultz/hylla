import { emit, listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import {
  type Agent,
  BUILTIN_AGENTS,
  loadAgents,
  newAgentId,
  saveActiveAgentId,
  saveCustomAgents,
} from "../lib/agents";

const CHANGED_EVENT = "hylla://ai-agents-changed";

/** Why a write was refused; `undefined` means it went ahead. */
export type WriteRefusal = string | undefined;

/**
 * A refusal before the write is known at once; a save is known only when the
 * desktop answers, so the caller awaits it before it calls the edit kept.
 */
export type WriteOutcome = WriteRefusal | Promise<WriteRefusal>;

const NOT_LOADED = "Agents have not loaded, so nothing was saved.";
const NOT_SAVED = "Your agents were not saved.";

type AgentsState = {
  /** True only once the stored agents are in memory. Writes wait for it. */
  hydrated: boolean;
  /** Why the last load failed, in plain words; `null` when it did not. */
  error: string | null;
  /** Why the last save failed, in plain words; `null` when it did not. */
  saveError: string | null;
  customAgents: Agent[];
  activeId: string;
  /** All agents, builtin first. */
  all: () => Agent[];
  /** Resolves when the load ends, failed or not: a failure is in `error`. */
  hydrate: () => Promise<void>;
  setActiveId: (id: string) => WriteOutcome;
  upsert: (agent: Agent) => WriteOutcome;
  remove: (id: string) => WriteOutcome;
};

/**
 * The custom list is stored whole, so a write built before the load ends would
 * replace every stored agent. One load at a time; a failed one is cleared so
 * the next hydrate tries again.
 */
let pending: Promise<void> | null = null;
/** One listener per window, however many loads it takes to succeed. */
let listening = false;
/**
 * What the desktop last confirmed it holds. A failed save rolls back to it,
 * so the screen never shows an edit that is gone at restart.
 */
let saved: { custom: Agent[]; activeId: string } = {
  custom: [],
  activeId: BUILTIN_AGENTS[0].id,
};

function reasonOf(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return String(err);
}

function broadcast(): void {
  void emit(CHANGED_EVENT);
}

export const useAgentsStore = create<AgentsState>((set, get) => {
  const failed = (err: unknown): string => {
    const reason = `${NOT_SAVED} ${reasonOf(err)}`;
    set({ saveError: reason });
    return reason;
  };

  const writeCustom = (next: Agent[]): Promise<WriteRefusal> => {
    set({ customAgents: next });
    return saveCustomAgents(next).then(
      () => {
        saved = { ...saved, custom: next };
        set({ saveError: null });
        broadcast();
        return undefined;
      },
      (err: unknown) => {
        // A later write already replaced this list and answers for itself.
        if (get().customAgents === next) set({ customAgents: saved.custom });
        return failed(err);
      },
    );
  };

  const writeActive = (id: string): Promise<WriteRefusal> => {
    set({ activeId: id });
    return saveActiveAgentId(id).then(
      () => {
        saved = { ...saved, activeId: id };
        set({ saveError: null });
        broadcast();
        return undefined;
      },
      (err: unknown) => {
        if (get().activeId === id) set({ activeId: saved.activeId });
        return failed(err);
      },
    );
  };

  return {
    hydrated: false,
    error: null,
    saveError: null,
    customAgents: [],
    activeId: BUILTIN_AGENTS[0].id,
    all: () => [...BUILTIN_AGENTS, ...get().customAgents],
    hydrate: () => {
      if (get().hydrated) return Promise.resolve();
      if (pending) return pending;
      pending = loadAgents().then(
        ({ custom, activeId }) => {
          saved = { custom, activeId };
          set({ customAgents: custom, activeId, hydrated: true, error: null });
          pending = null;
          if (listening) return;
          listening = true;
          void listen(CHANGED_EVENT, () => {
            loadAgents().then(
              (fresh) => {
                saved = { custom: fresh.custom, activeId: fresh.activeId };
                set({
                  customAgents: fresh.custom,
                  activeId: fresh.activeId,
                  hydrated: true,
                  error: null,
                });
              },
              // Another window changed the agents and this one could not read
              // them: a write now would undo that change, so writes stop until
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
    setActiveId: (id) => {
      if (!get().hydrated) return NOT_LOADED;
      return writeActive(id);
    },
    upsert: (agent) => {
      if (agent.builtIn) return "A built-in agent cannot be changed.";
      if (!get().hydrated) return NOT_LOADED;
      const list = get().customAgents;
      const idx = list.findIndex((a) => a.id === agent.id);
      const next =
        idx === -1
          ? [...list, agent]
          : list.map((a) => (a.id === agent.id ? agent : a));
      return writeCustom(next);
    },
    remove: (id) => {
      if (!get().hydrated) return NOT_LOADED;
      const next = get().customAgents.filter((a) => a.id !== id);
      return writeCustom(next).then((refusal) => {
        if (refusal !== undefined) return refusal;
        // The active agent moves off the removed one only once the removal
        // is kept, so a failed removal leaves the choice as it was.
        if (get().activeId !== id) return undefined;
        return writeActive(BUILTIN_AGENTS[0].id);
      });
    },
  };
});

export { newAgentId };
