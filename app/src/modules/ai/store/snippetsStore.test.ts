// @vitest-environment jsdom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Snippet } from "../lib/snippets";

/**
 * The snippet list is one settings.db row on the desktop, read and written
 * whole. A store that writes after a load it never finished writes a list
 * built from nothing, and every snippet the person kept is gone. Only the
 * desktop answers here, through Tauri's own IPC mock; the store, the snippet
 * library and the app store run for real.
 */

type StoreModule = typeof import("./snippetsStore");

/** What a window says after it saves the list. */
const CHANGED_EVENT = "hylla://ai-snippets-changed";

function snippet(id: string): Snippet {
  return {
    id,
    handle: id,
    name: `Snippet ${id}`,
    description: "",
    content: `body of ${id}`,
  };
}

const s1 = snippet("s1");
const s2 = snippet("s2");
const s3 = snippet("s3");

/** What the desktop's settings.db row holds. */
let stored: Snippet[] | null;
/** Every list the store asked the desktop to write, in order. */
let writes: Snippet[][];
/** How many times the store read the list. */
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

beforeEach(async () => {
  stored = null;
  writes = [];
  reads = 0;
  readAnswers = [];
  failWrite = null;
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      if (args.store !== "ai-snippets" || args.key !== "snippets") {
        throw `the test's desktop has no ${cmd} for ${String(args.store)}`;
      }
      switch (cmd) {
        case "hylla_app_store_get": {
          reads += 1;
          const answer = readAnswers.shift();
          return answer ? answer() : stored;
        }
        case "hylla_app_store_set":
          if (failWrite !== null) {
            const reason = failWrite;
            failWrite = null;
            throw reason;
          }
          writes.push(args.value as Snippet[]);
          stored = args.value as Snippet[];
          return null;
        default:
          throw `the test's desktop has no ${cmd}`;
      }
    },
    { shouldMockEvents: true },
  );
  // The store keeps whether it loaded at module scope: each spec loads it
  // fresh, as a new window does.
  vi.resetModules();
  mod = await import("./snippetsStore");
});

afterEach(() => {
  clearMocks();
});

describe("the snippet store after a failed load", () => {
  it("an upsert after a failed load never overwrites the stored snippets", async () => {
    stored = [s1, s2];
    readAnswers = [
      () => {
        throw "settings.db could not be read: database is locked";
      },
    ];
    const store = mod.useSnippetsStore;
    await store
      .getState()
      .hydrate()
      .catch(() => {});

    const outcome = attempt(() => store.getState().upsert(s3));
    await settle();

    expect(writes).toEqual([]);
    expect(stored).toEqual([s1, s2]);
    expect(outcome).not.toBeUndefined();
    expect(store.getState().hydrated).toBe(false);
    expect(errorOf(store.getState())).toBeTruthy();
  });

  it("a remove after a failed load never overwrites the stored snippets", async () => {
    stored = [s1, s2];
    readAnswers = [
      () => {
        throw "settings.db could not be read: database is locked";
      },
    ];
    const store = mod.useSnippetsStore;
    await store
      .getState()
      .hydrate()
      .catch(() => {});

    const outcome = attempt(() => store.getState().remove("s1"));
    await settle();

    expect(writes).toEqual([]);
    expect(stored).toEqual([s1, s2]);
    expect(outcome).not.toBeUndefined();
    expect(errorOf(store.getState())).toBeTruthy();
  });

  it("a load that failed is tried again by the next hydrate", async () => {
    stored = [s1];
    readAnswers = [
      () => {
        throw "settings.db could not be read: database is locked";
      },
    ];
    const store = mod.useSnippetsStore;
    await store
      .getState()
      .hydrate()
      .catch(() => {});
    await store.getState().hydrate();

    expect(reads).toBe(2);
    expect(store.getState().snippets).toEqual([s1]);
    expect(store.getState().hydrated).toBe(true);
    expect(errorOf(store.getState())).toBeFalsy();
  });

  it("listens for changes once, however many loads it took", async () => {
    stored = [s1];
    readAnswers = [
      () => {
        throw "settings.db could not be read: database is locked";
      },
    ];
    const store = mod.useSnippetsStore;
    await store
      .getState()
      .hydrate()
      .catch(() => {});
    await store.getState().hydrate();
    await settle();
    expect(reads).toBe(2);

    // Another window saved: each listener reads the list once.
    stored = [s1, s2];
    await emit(CHANGED_EVENT);
    await vi.waitFor(() => expect(store.getState().snippets).toEqual([s1, s2]));
    await settle();
    expect(reads).toBe(3);
  });

  it("a reload that fails adds no second listener when a later load succeeds", async () => {
    stored = [s1];
    const store = mod.useSnippetsStore;
    await store.getState().hydrate();
    await settle();
    expect(reads).toBe(1);

    // Another window saved and this one could not read it.
    readAnswers = [
      () => {
        throw "settings.db could not be read: database is locked";
      },
    ];
    await emit(CHANGED_EVENT);
    await vi.waitFor(() => expect(store.getState().hydrated).toBe(false));
    expect(reads).toBe(2);

    await store.getState().hydrate();
    await settle();
    expect(reads).toBe(3);
    expect(store.getState().hydrated).toBe(true);

    // A second listener would read the list twice here.
    stored = [s1, s2];
    await emit(CHANGED_EVENT);
    await vi.waitFor(() => expect(store.getState().snippets).toEqual([s1, s2]));
    await settle();
    expect(reads).toBe(4);
  });

  it("a reload that fails says why and turns writes off", async () => {
    stored = [s1];
    const store = mod.useSnippetsStore;
    await store.getState().hydrate();
    await settle();

    readAnswers = [
      () => {
        throw "settings.db could not be read: database is locked";
      },
    ];
    // A rejection the store does not catch fails the whole vitest run.
    await emit(CHANGED_EVENT);
    await vi.waitFor(() =>
      expect(errorOf(store.getState())).toContain("database is locked"),
    );
    expect(store.getState().hydrated).toBe(false);

    const outcome = attempt(() => store.getState().upsert(s3));
    await settle();
    expect(outcome).not.toBeUndefined();
    expect(writes).toEqual([]);
  });

  it("a second hydrate while the load is pending waits for that same load", async () => {
    stored = [s1];
    let release: (list: Snippet[]) => void = () => {};
    readAnswers = [
      () =>
        new Promise<Snippet[]>((resolve) => {
          release = resolve;
        }),
    ];
    const store = mod.useSnippetsStore;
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

    release([s1]);
    await Promise.all([first, second]);
    expect(settled.sort()).toEqual(["first", "second"]);
    expect(reads).toBe(1);
    expect(store.getState().snippets).toEqual([s1]);
    expect(store.getState().hydrated).toBe(true);
  });

  it("an upsert while the load is pending never writes", async () => {
    stored = [s1, s2];
    let release: (list: Snippet[]) => void = () => {};
    readAnswers = [
      () =>
        new Promise<Snippet[]>((resolve) => {
          release = resolve;
        }),
    ];
    const store = mod.useSnippetsStore;
    const loading = store.getState().hydrate();
    await settle();

    const outcome = attempt(() => store.getState().upsert(s3));
    await settle();

    expect(writes).toEqual([]);
    expect(stored).toEqual([s1, s2]);
    expect(outcome).not.toBeUndefined();

    release([s1, s2]);
    await loading;
    expect(store.getState().snippets).toEqual([s1, s2]);
    expect(stored).toEqual([s1, s2]);
  });
});

describe("the snippet store after a good load", () => {
  it("an upsert writes the stored snippets plus the new one", async () => {
    stored = [s1, s2];
    const store = mod.useSnippetsStore;
    await store.getState().hydrate();

    store.getState().upsert(s3);
    await vi.waitFor(() => expect(writes).toEqual([[s1, s2, s3]]));
    expect(store.getState().snippets).toEqual([s1, s2, s3]);
  });

  it("a save that fails says why and keeps the stored list", async () => {
    stored = [s1, s2];
    const store = mod.useSnippetsStore;
    await store.getState().hydrate();
    failWrite = "settings.db could not be written: disk is full";

    // A rejection the store does not catch fails the whole vitest run, so
    // this spec also proves the store handles it.
    const saving = attempt(() => store.getState().upsert(s3));
    await Promise.resolve(saving).catch(() => {});
    await vi.waitFor(() =>
      expect(failureOf(store.getState())).toContain("disk is full"),
    );
    await settle();

    expect(writes).toEqual([]);
    expect(stored).toEqual([s1, s2]);
    // The edit is gone at restart, so the list must not show it as kept.
    expect(store.getState().snippets).toEqual([s1, s2]);
  });
});
