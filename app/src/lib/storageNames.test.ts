// @vitest-environment jsdom
import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { KEYRING_SERVICE } from "@/modules/ai/config";
import { mruSnapshot } from "@/modules/command-palette/lib/mru";
import { beforeEach, describe, expect, it } from "vitest";
import { APP_STORES } from "./appStore";
import { LEGACY_LOCAL_KEYS, LOCAL_KEYS, readLocal } from "./storageNames";

const FORK = /terax/i;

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

  it("reads the older name once and writes it under the current one", () => {
    window.localStorage.setItem(old, "saved");
    expect(readLocal(key)).toBe("saved");
    expect(window.localStorage.getItem(key)).toBe("saved");
    // Copied, not moved.
    expect(window.localStorage.getItem(old)).toBe("saved");
  });

  it("lets the current value win", () => {
    window.localStorage.setItem(old, "stale");
    window.localStorage.setItem(key, "current");
    expect(readLocal(key)).toBe("current");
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

  it("keeps an older name for every current key, and only the fork's", () => {
    for (const key of Object.values(LOCAL_KEYS)) {
      expect(LEGACY_LOCAL_KEYS[key], key).toMatch(FORK);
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
