import { readFileSync } from "node:fs";
import path from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  ALIVE_KEY,
  type LinkDeclaration,
  RETRY_KEYS,
  SETTING_WORDS,
} from "./reconnect";

const store = vi.hoisted(() => ({
  opened: [] as string[],
  read: [] as string[],
  values: {} as Record<string, unknown>,
  unreadable: null as string | null,
}));

vi.mock("@tauri-apps/plugin-store", () => ({
  LazyStore: class {
    constructor(file: string) {
      store.opened.push(file);
    }
    async get(key: string) {
      store.read.push(key);
      if (store.unreadable !== null) throw new Error(store.unreadable);
      return store.values[key];
    }
  },
}));

function file(at: string): string {
  return readFileSync(path.resolve(__dirname, "../../../", at), "utf8");
}

const shipped = (): Record<string, unknown> =>
  JSON.parse(file("mobile/src-tauri/defaults/phone-link.json"));

async function load(): Promise<LinkDeclaration> {
  const m = await import("./phoneStore");
  return m.loadLinkDeclaration();
}

const problemOf = (d: { ok: boolean; problem?: string }) =>
  d.ok ? "" : (d.problem ?? "");

beforeEach(() => {
  vi.resetModules();
  store.opened = [];
  store.read = [];
  store.values = shipped();
  store.unreadable = null;
});

describe("the phone reads its own declaration", () => {
  // Opening the wrong file reads an empty store, which is every key unset and a
  // phone that stops redialling — with the shell's seed sitting in the file it
  // never opened.
  it("opens the store the shell seeds, and not before it is asked", async () => {
    const m = await import("./phoneStore");
    expect(store.opened).toEqual([]);
    const declared = /pub const STORE: &str = "(?<name>[^"]+)"/.exec(
      file("mobile/src-tauri/src/phone_lock.rs"),
    )?.groups?.name;
    expect(m.phoneStore()).toBe(m.phoneStore());
    expect(store.opened).toEqual([declared]);
  });

  it("reads every declared key and nothing else", async () => {
    await load();
    expect([...store.read].sort()).toEqual(
      [...Object.values(RETRY_KEYS), ALIVE_KEY].sort(),
    );
  });

  // The positive control: without it every refusal below could be the harness
  // reading nothing rather than the loader refusing something.
  it("the shipped default declares both halves", async () => {
    expect(await load()).toEqual({
      retry: {
        ok: true,
        policy: {
          firstMs: shipped()[RETRY_KEYS.firstMs],
          maxMs: shipped()[RETRY_KEYS.maxMs],
          attempts: shipped()[RETRY_KEYS.attempts],
        },
      },
      alive: { ok: true, ms: shipped()[ALIVE_KEY] },
    });
  });

  it("a key the store does not hold leaves its own half undeclared", async () => {
    delete store.values[ALIVE_KEY];
    const noAlive = await load();
    expect(noAlive.alive).toEqual({
      ok: false,
      problem: `${SETTING_WORDS[ALIVE_KEY]} is not set`,
    });
    expect(noAlive.retry.ok).toBe(true);

    store.values = shipped();
    delete store.values[RETRY_KEYS.attempts];
    const noRetry = await load();
    expect(problemOf(noRetry.retry)).toContain(
      SETTING_WORDS[RETRY_KEYS.attempts],
    );
    expect(noRetry.alive.ok).toBe(true);
  });

  it("a value that is not a bound is not read as one", async () => {
    for (const bad of [0, -1, 1.5, "4000", true, null]) {
      store.values = { ...shipped(), [ALIVE_KEY]: bad };
      const read = await load();
      expect(read.alive.ok, `${ALIVE_KEY}=${String(bad)}`).toBe(false);
      expect(problemOf(read.alive)).toContain(SETTING_WORDS[ALIVE_KEY]);
      expect(read.retry.ok).toBe(true);
    }
  });

  // A store that cannot be read is the one case where the phone knows nothing:
  // guessing a bound here would redial, or tear down a healthy link, on a
  // schedule the user never wrote.
  it("an unreadable store declares neither half, and says why", async () => {
    store.unreadable = "store unavailable";
    const read = await load();
    expect(read.retry.ok).toBe(false);
    expect(read.alive.ok).toBe(false);
    expect(problemOf(read.retry)).toContain("store unavailable");
    expect(problemOf(read.alive)).toBe(problemOf(read.retry));
  });
});
