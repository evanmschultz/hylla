import { vi } from "vitest";

/**
 * jsdom here exposes no `localStorage`, so a test that types into a kept
 * field would be told the text is not being kept. A Map-backed store stands
 * in; call from `beforeEach`, and `vi.unstubAllGlobals()` after.
 */
export function stubDraftStorage(): Storage {
  const m = new Map<string, string>();
  const store: Storage = {
    get length() {
      return m.size;
    },
    clear: () => m.clear(),
    getItem: (k) => m.get(k) ?? null,
    key: (i) => [...m.keys()][i] ?? null,
    removeItem: (k) => void m.delete(k),
    setItem: (k, v) => void m.set(k, String(v)),
  };
  vi.stubGlobal("localStorage", store);
  return store;
}
