import { beforeEach, describe, expect, it, vi } from "vitest";

/**
 * The carry through the real `idbCarry` wiring, over a small IndexedDB fake
 * whose writes land only when their transaction commits. jsdom has no
 * IndexedDB, and the orchestration test drives a map, so without this the
 * "old database deleted only after the copy commits" rule has no guard on the
 * layer that can break it.
 */
type Db = Map<string, Blob>;

const idb = vi.hoisted(() => ({
  dbs: new Map<string, Map<string, Blob>>(),
  /** Database name whose next readwrite commit aborts, as a full disk does. */
  abortCommitOf: null as string | null,
}));

function later(fn: () => void) {
  setTimeout(fn, 0);
}

function fakeRequest<T>(run: () => T, done: () => void) {
  const req: {
    result?: T;
    error: unknown;
    onsuccess: null | (() => void);
    onerror: null | (() => void);
  } = { error: null, onsuccess: null, onerror: null };
  later(() => {
    req.result = run();
    req.onsuccess?.();
    done();
  });
  return req;
}

function fakeDb(name: string) {
  return {
    close() {},
    onclose: null as null | (() => void),
    transaction(_store: string, mode: string) {
      const data = idb.dbs.get(name) as Db;
      const staged = new Map(data);
      let pending = 0;
      const tx = {
        error: null as unknown,
        oncomplete: null as null | (() => void),
        onerror: null as null | (() => void),
        onabort: null as null | (() => void),
        objectStore: () => store,
      };
      const settle = () => {
        pending -= 1;
        later(() => {
          if (pending !== 0) return;
          pending = -1;
          if (mode === "readwrite" && idb.abortCommitOf === name) {
            tx.error = new DOMException("full", "QuotaExceededError");
            tx.onabort?.();
            return;
          }
          if (mode === "readwrite") {
            data.clear();
            for (const [k, v] of staged) data.set(k, v);
          }
          tx.oncomplete?.();
        });
      };
      const op = <T>(run: () => T) => {
        pending += 1;
        return fakeRequest(run, settle);
      };
      const store = {
        getAllKeys: () => op(() => [...staged.keys()]),
        getAll: () => op(() => [...staged.values()]),
        getKey: (k: string) => op(() => (staged.has(k) ? k : undefined)),
        get: (k: string) => op(() => staged.get(k)),
        put: (v: Blob, k: string) => op(() => void staged.set(k, v)),
        delete: (k: string) => op(() => void staged.delete(k)),
      };
      return tx;
    },
  };
}

function installFakeIndexedDb() {
  vi.stubGlobal("indexedDB", {
    databases: async () => [...idb.dbs.keys()].map((name) => ({ name })),
    open(name: string) {
      const req = {
        result: null as unknown,
        error: null,
        onupgradeneeded: null as null | (() => void),
        onsuccess: null as null | (() => void),
        onerror: null,
        onblocked: null,
      };
      later(() => {
        const fresh = !idb.dbs.has(name);
        if (fresh) idb.dbs.set(name, new Map());
        req.result = Object.assign(fakeDb(name), {
          createObjectStore: () => {},
        });
        if (fresh) req.onupgradeneeded?.();
        req.onsuccess?.();
      });
      return req;
    },
    deleteDatabase(name: string) {
      const req = {
        error: null,
        onsuccess: null as null | (() => void),
        onerror: null,
        onblocked: null,
      };
      later(() => {
        idb.dbs.delete(name);
        req.onsuccess?.();
      });
      return req;
    },
  });
}

async function freshModule() {
  vi.resetModules();
  return import("./bgImageStore");
}

beforeEach(() => {
  idb.dbs = new Map();
  idb.abortCommitOf = null;
  installFakeIndexedDb();
});

describe("background images carried through IndexedDB", () => {
  it("reach the current database, and the old one is gone", async () => {
    const old = new Blob(["old"]);
    idb.dbs.set("terax-bg-images", new Map([["a", old]]));
    const { getBgImage } = await freshModule();
    expect(await getBgImage("a")).toBe(old);
    expect(idb.dbs.has("terax-bg-images")).toBe(false);
  });

  it("stay in the old database when the copy's commit aborts", async () => {
    const old = new Blob(["old"]);
    idb.dbs.set("terax-bg-images", new Map([["a", old]]));
    idb.abortCommitOf = "hylla-bg-images";
    const { getBgImage } = await freshModule();
    await expect(getBgImage("a")).rejects.toBeDefined();
    expect(idb.dbs.get("terax-bg-images")?.get("a")).toBe(old);
  });
});
