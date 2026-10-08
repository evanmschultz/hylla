import { vi } from "vitest";

/**
 * A small IndexedDB, at the browser's own boundary, for a page that keeps
 * background images in it: jsdom has none. Writes land only when their
 * transaction commits, as they do in a browser.
 */
type Db = Map<string, Blob>;

export const idb = {
  /** Every database, by name, as it stands after its last commit. */
  dbs: new Map<string, Db>(),
  /** Database name whose next readwrite commit aborts, as a full disk does. */
  abortCommitOf: null as string | null,
};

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

/** Puts this IndexedDB where the page looks for the browser's. */
export function installFakeIndexedDb() {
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
