// @vitest-environment jsdom
import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { KEYRING_SERVICE } from "@/modules/ai/config";
import { mruSnapshot } from "@/modules/command-palette/lib/mru";
import { beforeEach, describe, expect, it } from "vitest";
import { APP_STORES } from "./appStore";
import {
  FORKED_APP_NAME as FORK,
  LEGACY_LOCAL_KEYS,
  LOCAL_KEYS,
  NEW_LOCAL_KEYS,
  readLocal,
} from "./storageNames";

// Node's flag-gated `localStorage` shadows jsdom's with undefined here.
function memoryStorage(): Storage {
  const m = new Map<string, string>();
  return {
    get length() {
      return m.size;
    },
    clear: () => m.clear(),
    getItem: (k) => m.get(k) ?? null,
    key: (i) => [...m.keys()][i] ?? null,
    removeItem: (k) => void m.delete(k),
    setItem: (k, v) => void m.set(k, String(v)),
  };
}

beforeEach(() => {
  Object.defineProperty(window, "localStorage", {
    configurable: true,
    value: memoryStorage(),
  });
});

describe("carrying a value forward", () => {
  const key = LOCAL_KEYS.miniWindowGeometry;
  const old = LEGACY_LOCAL_KEYS[key];

  it("moves the older name's value under the current one", () => {
    window.localStorage.setItem(old, "saved");
    expect(readLocal(key)).toBe("saved");
    expect(window.localStorage.getItem(key)).toBe("saved");
    expect(window.localStorage.getItem(old)).toBeNull();
  });

  it("lets the current value win and drops the older one", () => {
    window.localStorage.setItem(old, "stale");
    window.localStorage.setItem(key, "current");
    expect(readLocal(key)).toBe("current");
    expect(window.localStorage.getItem(old)).toBeNull();
  });

  it("never brings back a value the app removed", () => {
    window.localStorage.setItem(old, "saved");
    readLocal(key);
    window.localStorage.removeItem(key);
    expect(readLocal(key)).toBeNull();
  });

  it("keeps the older value when the write under the current name fails", () => {
    window.localStorage.setItem(old, "saved");
    const storage = window.localStorage;
    const failing: Storage = {
      ...storage,
      getItem: (k) => storage.getItem(k),
      removeItem: (k) => storage.removeItem(k),
      setItem: () => {
        throw new DOMException("full", "QuotaExceededError");
      },
    };
    Object.defineProperty(window, "localStorage", {
      configurable: true,
      value: failing,
    });
    expect(() => readLocal(key)).toThrow("full");
    expect(storage.getItem(old)).toBe("saved");
  });

  it("reads nothing when neither exists", () => {
    expect(readLocal(key)).toBeNull();
    expect(window.localStorage.length).toBe(0);
  });

  it("reaches the command palette ranking", () => {
    window.localStorage.setItem(
      LEGACY_LOCAL_KEYS[LOCAL_KEYS.paletteMru],
      JSON.stringify({ "tab.new": 5 }),
    );
    expect(mruSnapshot()).toEqual({ "tab.new": 5 });
  });
});

describe("no persisted name carries the fork", () => {
  it("covers the keychain service, every desktop store and every key", () => {
    const names = [
      KEYRING_SERVICE,
      ...Object.values(APP_STORES).map((s) => s.name),
      ...Object.values(LOCAL_KEYS),
    ];
    expect(names.filter((n) => FORK.test(n))).toEqual([]);
  });

  it("keeps an older name for every key the fork wrote, and only the fork's", () => {
    const legacy: Record<string, string | undefined> = LEGACY_LOCAL_KEYS;
    for (const key of Object.values(LOCAL_KEYS)) {
      if (NEW_LOCAL_KEYS.has(key)) {
        expect(legacy[key], key).toBeUndefined();
      } else {
        expect(legacy[key], key).toMatch(FORK);
      }
    }
  });

  it("no module reads a current key around the carry", () => {
    const appSrc = path.resolve(__dirname, "..");
    const direct: string[] = [];
    const walk = (dir: string) => {
      for (const name of readdirSync(dir)) {
        const full = path.join(dir, name);
        if (statSync(full).isDirectory()) walk(full);
        else if (/\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name)) {
          const src = readFileSync(full, "utf8");
          if (!src.includes("@/lib/storageNames")) continue;
          const raw = src.match(/localStorage\.getItem\([^)]*\)/g);
          if (raw) direct.push(`${path.relative(appSrc, full)}: ${raw}`);
        }
      }
    };
    walk(appSrc);
    expect(direct).toEqual([]);
  });
});
