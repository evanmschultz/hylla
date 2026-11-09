// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent } from "../lib/agents";

/**
 * The custom agent list is one key of one settings.db row on the desktop,
 * read and written whole. A store that writes after a load it never finished
 * writes a list built from nothing, and every agent the person made is gone.
 * Only the desktop answers here, through Tauri's own IPC mock; the store, the
 * agent library and the app store run for real.
 */

type StoreModule = typeof import("./agentsStore");

const KEY_CUSTOM = "customAgents";
const KEY_ACTIVE = "activeAgentId";
/** What a window says after it saves the agents. */
const CHANGED_EVENT = "hylla://ai-agents-changed";

function agent(id: string, name = `Agent ${id}`): Agent {
  return {
    id,
    name,
    description: "",
    instructions: `instructions of ${id}`,
    icon: "spark",
    builtIn: false,
  };
}

const a1 = agent("a1");
const a2 = agent("a2");
const a3 = agent("a3");

/** What the desktop's settings.db row holds, key by key. */
let stored: Map<string, unknown>;
/** Every key and value the store asked the desktop to write, in order. */
let writes: Array<{ key: string; value: unknown }>;
/** How many times the store read the row. */
let reads: number;
/**
 * How the desktop answers each read, in turn; once used up it answers with
 * what it holds.
 */
let readAnswers: Array<() => unknown>;
/** Why the desktop refuses the next write; `null` lets it through. */
let failWrite: string | null;

let mod: StoreModule;

const settle = () => new Promise((r) => setTimeout(r, 0));

/** A refusal is a throw or a returned outcome; `undefined` means it went ahead. */
function attempt(run: () => unknown): unknown {
  try {
    return run();
  } catch (err) {
    return err ?? "threw";
  }
}

/** The failed load the person must see. */
function errorOf(state: object): unknown {
  return (state as { error?: unknown }).error;
}

/**
 * The failed save the person must see: a field of its own or the shared
 * `error`, so long as it is plain words.
 */
function failureOf(state: object): string | undefined {
  const { saveError, error } = state as {
    saveError?: unknown;
    error?: unknown;
  };
  for (const v of [saveError, error]) {
    if (typeof v === "string" && v.length > 0) return v;
  }
  return undefined;
}

function entries(): Array<[string, unknown]> {
  return [...stored.entries()];
}

function storedAgents(): unknown {
  return stored.get(KEY_CUSTOM);
}

const locked = () => {
  throw "settings.db could not be read: database is locked";
};

beforeEach(async () => {
  stored = new Map();
  writes = [];
  reads = 0;
  readAnswers = [];
  failWrite = null;
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      if (args.store !== "ai-agents") {
        throw `the test's desktop has no ${cmd} for ${String(args.store)}`;
      }
      switch (cmd) {
        case "hylla_app_store_entries": {
          reads += 1;
          const answer = readAnswers.shift();
          return answer ? answer() : entries();
        }
        case "hylla_app_store_set": {
          if (failWrite !== null) {
            const reason = failWrite;
            failWrite = null;
            throw reason;
          }
          const key = String(args.key);
          writes.push({ key, value: args.value });
          stored.set(key, args.value);
          return null;
        }
        default:
          throw `the test's desktop has no ${cmd}`;
      }
    },
    { shouldMockEvents: true },
  );
  // The store keeps whether it loaded at module scope: each spec loads it
  // fresh, as a new window does.
  vi.resetModules();
  mod = await import("./agentsStore");
});

afterEach(() => {
  clearMocks();
});

async function failedLoad(): Promise<StoreModule["useAgentsStore"]> {
  stored.set(KEY_CUSTOM, [a1, a2]);
  stored.set(KEY_ACTIVE, "a2");
  readAnswers = [locked];
  const store = mod.useAgentsStore;
  await store
    .getState()
    .hydrate()
    .catch(() => {});
  return store;
}

describe("the agent store after a failed load", () => {
  it("adding an agent after a failed load never overwrites the stored agents", async () => {
    const store = await failedLoad();

    const outcome = attempt(() => store.getState().upsert(a3));
    await settle();

    expect(writes).toEqual([]);
    expect(storedAgents()).toEqual([a1, a2]);
    expect(outcome).not.toBeUndefined();
    expect(store.getState().hydrated).toBe(false);
    expect(errorOf(store.getState())).toBeTruthy();
  });

  it("editing an agent after a failed load never overwrites the stored agents", async () => {
    const store = await failedLoad();

    const outcome = attempt(() =>
      store.getState().upsert(agent("a1", "Renamed")),
    );
    await settle();

    expect(writes).toEqual([]);
    expect(storedAgents()).toEqual([a1, a2]);
    expect(outcome).not.toBeUndefined();
    expect(errorOf(store.getState())).toBeTruthy();
  });

  it("removing an agent after a failed load never overwrites the stored agents", async () => {
    const store = await failedLoad();

    const outcome = attempt(() => store.getState().remove("a1"));
    await settle();

    expect(writes).toEqual([]);
    expect(storedAgents()).toEqual([a1, a2]);
    expect(stored.get(KEY_ACTIVE)).toBe("a2");
    expect(outcome).not.toBeUndefined();
    expect(errorOf(store.getState())).toBeTruthy();
  });

  it("a load that failed is tried again by the next hydrate", async () => {
    const store = await failedLoad();
    await store.getState().hydrate();

    expect(reads).toBe(2);
    expect(store.getState().customAgents).toEqual([a1, a2]);
    expect(store.getState().activeId).toBe("a2");
    expect(store.getState().hydrated).toBe(true);
    expect(errorOf(store.getState())).toBeFalsy();
  });

  it("listens for changes once, however many loads it took", async () => {
    const store = await failedLoad();
    await store.getState().hydrate();
    await settle();
    expect(reads).toBe(2);

    // Another window saved: each listener reads the row once.
    stored.set(KEY_CUSTOM, [a1, a2, a3]);
    await emit(CHANGED_EVENT);
    await vi.waitFor(() =>
      expect(store.getState().customAgents).toEqual([a1, a2, a3]),
    );
    await settle();
    expect(reads).toBe(3);
  });

  it("a second hydrate while the load is pending waits for that same load", async () => {
    stored.set(KEY_CUSTOM, [a1]);
    let release: (rows: Array<[string, unknown]>) => void = () => {};
    readAnswers = [
      () =>
        new Promise<Array<[string, unknown]>>((resolve) => {
          release = resolve;
        }),
    ];
    const store = mod.useAgentsStore;
    const settled: string[] = [];
    const first = store
      .getState()
      .hydrate()
      .then(() => settled.push("first"));
    const second = store
      .getState()
      .hydrate()
      .then(() => settled.push("second"));
    await settle();

    expect(settled).toEqual([]);
    expect(store.getState().hydrated).toBe(false);

    release(entries());
    await Promise.all([first, second]);
    expect(settled.sort()).toEqual(["first", "second"]);
    expect(reads).toBe(1);
    expect(store.getState().customAgents).toEqual([a1]);
    expect(store.getState().hydrated).toBe(true);
  });

  it("an add while the load is pending never writes", async () => {
    stored.set(KEY_CUSTOM, [a1, a2]);
    let release: (rows: Array<[string, unknown]>) => void = () => {};
    readAnswers = [
      () =>
        new Promise<Array<[string, unknown]>>((resolve) => {
          release = resolve;
        }),
    ];
    const store = mod.useAgentsStore;
    const loading = store.getState().hydrate();
    await settle();

    const outcome = attempt(() => store.getState().upsert(a3));
    await settle();

    expect(writes).toEqual([]);
    expect(storedAgents()).toEqual([a1, a2]);
    expect(outcome).not.toBeUndefined();

    release(entries());
    await loading;
    expect(store.getState().customAgents).toEqual([a1, a2]);
    expect(storedAgents()).toEqual([a1, a2]);
  });

  it("choosing an agent after a failed load never writes", async () => {
    const store = await failedLoad();

    const outcome = attempt(() => store.getState().setActiveId("a1"));
    await settle();

    expect(writes).toEqual([]);
    expect(stored.get(KEY_ACTIVE)).toBe("a2");
    expect(outcome).not.toBeUndefined();
  });

  it("choosing an agent while the load is pending never writes", async () => {
    stored.set(KEY_CUSTOM, [a1, a2]);
    stored.set(KEY_ACTIVE, "a2");
    let release: (rows: Array<[string, unknown]>) => void = () => {};
    readAnswers = [
      () =>
        new Promise<Array<[string, unknown]>>((resolve) => {
          release = resolve;
        }),
    ];
    const store = mod.useAgentsStore;
    const loading = store.getState().hydrate();
    await settle();

    const outcome = attempt(() => store.getState().setActiveId("a1"));
    await settle();

    expect(writes).toEqual([]);
    expect(outcome).not.toBeUndefined();

    release(entries());
    await loading;
    expect(store.getState().activeId).toBe("a2");
    expect(stored.get(KEY_ACTIVE)).toBe("a2");
  });

  it("a reload that fails adds no second listener when a later load succeeds", async () => {
    stored.set(KEY_CUSTOM, [a1]);
    const store = mod.useAgentsStore;
    await store.getState().hydrate();
    await settle();
    expect(reads).toBe(1);

    // Another window saved and this one could not read it.
    readAnswers = [locked];
    await emit(CHANGED_EVENT);
    await vi.waitFor(() => expect(store.getState().hydrated).toBe(false));
    expect(reads).toBe(2);

    await store.getState().hydrate();
    await settle();
    expect(reads).toBe(3);
    expect(store.getState().hydrated).toBe(true);

    // A second listener would read the row twice here.
    stored.set(KEY_CUSTOM, [a1, a2]);
    await emit(CHANGED_EVENT);
    await vi.waitFor(() =>
      expect(store.getState().customAgents).toEqual([a1, a2]),
    );
    await settle();
    expect(reads).toBe(4);
  });

  it("a reload that fails says why and turns writes off", async () => {
    stored.set(KEY_CUSTOM, [a1]);
    const store = mod.useAgentsStore;
    await store.getState().hydrate();
    await settle();

    readAnswers = [locked];
    // A rejection the store does not catch fails the whole vitest run.
    await emit(CHANGED_EVENT);
    await vi.waitFor(() =>
      expect(errorOf(store.getState())).toContain("database is locked"),
    );
    expect(store.getState().hydrated).toBe(false);

    const outcome = attempt(() => store.getState().upsert(a3));
    await settle();
    expect(outcome).not.toBeUndefined();
    expect(writes).toEqual([]);
  });
});

describe("the agent store after a good load", () => {
  it("an add writes the stored agents plus the new one", async () => {
    stored.set(KEY_CUSTOM, [a1, a2]);
    const store = mod.useAgentsStore;
    await store.getState().hydrate();

    store.getState().upsert(a3);
    await vi.waitFor(() =>
      expect(writes).toEqual([{ key: KEY_CUSTOM, value: [a1, a2, a3] }]),
    );
    expect(store.getState().customAgents).toEqual([a1, a2, a3]);
  });

  it("a save that fails says why and keeps the stored agents", async () => {
    stored.set(KEY_CUSTOM, [a1, a2]);
    const store = mod.useAgentsStore;
    await store.getState().hydrate();
    failWrite = "settings.db could not be written: disk is full";

    // A rejection the store does not catch fails the whole vitest run, so
    // this spec also proves the store handles it.
    const saving = attempt(() => store.getState().upsert(a3));
    await Promise.resolve(saving).catch(() => {});
    await vi.waitFor(() =>
      expect(failureOf(store.getState())).toContain("disk is full"),
    );
    await settle();

    expect(writes).toEqual([]);
    expect(storedAgents()).toEqual([a1, a2]);
    // The edit is gone at restart, so the list must not show it as kept.
    expect(store.getState().customAgents).toEqual([a1, a2]);
  });
});
