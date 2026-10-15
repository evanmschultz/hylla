// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import path from "node:path";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  mockPhoneShell,
  PHONE_STORE,
  type ShellCall,
} from "./phoneShell.test-support";
import {
  ALIVE_KEY,
  type LinkDeclaration,
  PATH_KEY,
  RETRY_KEYS,
  SETTING_WORDS,
} from "./reconnect";

function file(at: string): string {
  return readFileSync(path.resolve(__dirname, "../../../", at), "utf8");
}

/** Every shipped declaration the phone's boot seeds into its store. */
const shipped = (): Record<string, unknown> => ({
  ...JSON.parse(file("mobile/src-tauri/defaults/phone-link.json")),
  ...JSON.parse(file("mobile/src-tauri/defaults/phone-route.json")),
});

/** The phone's store file as the shell holds it, and whether it can be read. */
let values: Record<string, unknown> = {};
let unreadable: string | null = null;
let calls: ShellCall[] = [];

/** Every store file the phone opened, and every key it read, in order. */
const opened = () =>
  calls
    .filter((c) => c.cmd === "plugin:store|load")
    .map((c) => (c.args as { path: string }).path);
const read = () =>
  calls
    .filter((c) => c.cmd === "plugin:store|get")
    .map((c) => (c.args as { key: string }).key);

async function load(): Promise<LinkDeclaration> {
  const m = await import("./phoneStore");
  return m.loadLinkDeclaration();
}

const problemOf = (d: { ok: boolean; problem?: string }) =>
  d.ok ? "" : (d.problem ?? "");

beforeEach(() => {
  vi.resetModules();
  values = shipped();
  unreadable = null;
  calls = mockPhoneShell({
    // Read per call, so a spec may change the file before the phone reads it.
    files: {
      get [PHONE_STORE]() {
        return values;
      },
    },
    answer: (cmd) => {
      if (unreadable !== null && cmd === "plugin:store|get") {
        throw new Error(unreadable);
      }
      return undefined;
    },
  });
});

afterEach(() => clearMocks());

describe("the phone reads its own declaration", () => {
  // Opening the wrong file reads an empty store, which is every key unset and a
  // phone that stops redialling — with the shell's seed sitting in the file it
  // never opened.
  it("opens the store the shell seeds, and not before it is asked", async () => {
    const m = await import("./phoneStore");
    expect(m.phoneStore()).toBe(m.phoneStore());
    expect(opened()).toEqual([]);
    const declared = /pub const STORE: &str = "(?<name>[^"]+)"/.exec(
      file("mobile/src-tauri/src/phone_lock.rs"),
    )?.groups?.name;

    await m.loadLinkDeclaration();

    expect(opened()).toEqual([declared]);
  });

  it("reads every declared key and nothing else", async () => {
    await load();
    expect([...read()].sort()).toEqual(
      [...Object.values(RETRY_KEYS), ALIVE_KEY, PATH_KEY].sort(),
    );
  });

  // The positive control: without it every refusal below could be the harness
  // reading nothing rather than the loader refusing something.
  it("the shipped default declares every part", async () => {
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
      path: { ok: true, ms: shipped()[PATH_KEY] },
    });
  });

  it("a store without the network check leaves only switching undeclared", async () => {
    delete values[PATH_KEY];
    const declared = await load();
    expect([declared.path, declared.retry.ok, declared.alive.ok]).toEqual([
      { ok: false, problem: `${SETTING_WORDS[PATH_KEY]} is not set` },
      true,
      true,
    ]);
  });

  it("a key the store does not hold leaves its own half undeclared", async () => {
    delete values[ALIVE_KEY];
    const noAlive = await load();
    expect(noAlive.alive).toEqual({
      ok: false,
      problem: `${SETTING_WORDS[ALIVE_KEY]} is not set`,
    });
    expect(noAlive.retry.ok).toBe(true);

    values = shipped();
    delete values[RETRY_KEYS.attempts];
    vi.resetModules();
    const noRetry = await load();
    expect(problemOf(noRetry.retry)).toContain(
      SETTING_WORDS[RETRY_KEYS.attempts],
    );
    expect(noRetry.alive.ok).toBe(true);
  });

  it("a value that is not a bound is not read as one", async () => {
    for (const bad of [0, -1, 1.5, "4000", true, null]) {
      values = { ...shipped(), [ALIVE_KEY]: bad };
      vi.resetModules();
      const declared = await load();
      expect(declared.alive.ok, `${ALIVE_KEY}=${String(bad)}`).toBe(false);
      expect(problemOf(declared.alive)).toContain(SETTING_WORDS[ALIVE_KEY]);
      expect(declared.retry.ok).toBe(true);
    }
  });

  // A store that cannot be read is the one case where the phone knows nothing:
  // guessing a bound here would redial, or tear down a healthy link, on a
  // schedule the user never wrote.
  it("an unreadable store declares neither half, and says why", async () => {
    unreadable = "store unavailable";
    const declared = await load();
    expect(declared.retry.ok).toBe(false);
    expect(declared.alive.ok).toBe(false);
    expect(problemOf(declared.retry)).toContain("store unavailable");
    expect(problemOf(declared.alive)).toBe(problemOf(declared.retry));
  });
});
