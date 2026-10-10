// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { APP_STORES, appStore, LEGACY_PHONE_FILES } from "./appStore";
import { FORKED_APP_NAME } from "./storageNames";

// The app's stores run for real, over the store plugin's own JS on the phone.
// Only the native side answers, through Tauri's own IPC mock: the desktop's
// settings.db commands, and the store plugin's commands over files held here.

type Call = [string, Record<string, unknown>];

/** Every desktop command, in order. */
let invoked: Call[];
/** Every file the store plugin was asked to open, with its options. */
let loads: [string, unknown][];
/** What each phone file holds on disk, by file name. */
let disk: Map<string, Map<string, unknown>>;
/** A file whose save the disk refuses. */
let failSaveOf: string | null;

/**
 * The store plugin as the phone runs it: a file opened twice is one store, its
 * edits stay in memory until `save`, and `save` writes the whole file.
 */
function answerIpc(): void {
  const rids = new Map<string, number>();
  const paths = new Map<number, string>();
  const memory = new Map<number, Map<string, unknown>>();
  mockIPC((cmd, raw) => {
    const args = (raw ?? {}) as Record<string, unknown>;
    if (!cmd.startsWith("plugin:store|")) {
      invoked.push([cmd, args]);
      return cmd === "hylla_app_store_get" ? null : [];
    }
    if (cmd === "plugin:store|load") {
      const path = String(args.path);
      loads.push([path, args.options]);
      let rid = rids.get(path);
      if (rid === undefined) {
        rid = rids.size + 1;
        rids.set(path, rid);
        paths.set(rid, path);
        memory.set(rid, new Map(disk.get(path) ?? []));
      }
      return rid;
    }
    const rid = args.rid as number;
    const held = memory.get(rid);
    if (!held) throw new Error(`no store with rid ${rid}`);
    const key = String(args.key);
    switch (cmd) {
      case "plugin:store|get":
        return [held.get(key) ?? null, held.has(key)];
      case "plugin:store|set":
        held.set(key, args.value);
        return null;
      case "plugin:store|delete":
        return held.delete(key);
      case "plugin:store|clear":
        held.clear();
        return null;
      case "plugin:store|entries":
        return [...held.entries()];
      case "plugin:store|save": {
        const path = paths.get(rid) as string;
        if (failSaveOf === path) throw "disk full";
        disk.set(path, new Map(held));
        return null;
      }
      default:
        throw new Error(`unanswered IPC command: ${cmd}`);
    }
  });
}

beforeEach(() => {
  invoked = [];
  loads = [];
  disk = new Map();
  failSaveOf = null;
  answerIpc();
});

afterEach(() => {
  clearMocks();
  vi.unstubAllEnvs();
});

/** The phone build: the one switch for phone chrome and phone storage. */
const onThePhone = () => vi.stubEnv("MODE", "mobile");

describe("app stores", () => {
  it("on the desktop, reach settings.db through the host and never a file", async () => {
    const store = appStore("aiSessions");
    await store.set("sessions", [1]);
    await store.delete("messages:a");
    await store.entries();
    expect(await store.get("activeId")).toBeUndefined();
    expect(loads).toEqual([]);
    expect(invoked).toEqual([
      [
        "hylla_app_store_set",
        { store: "ai-sessions", key: "sessions", value: [1] },
      ],
      ["hylla_app_store_delete", { store: "ai-sessions", key: "messages:a" }],
      ["hylla_app_store_entries", { store: "ai-sessions" }],
      ["hylla_app_store_get", { store: "ai-sessions", key: "activeId" }],
    ]);
  });

  it("on the phone, keep each store in the phone's own file", async () => {
    onThePhone();
    await appStore("spaces").entries();
    await appStore("settings").entries();
    const current = loads.filter(
      ([path]) => !Object.values(LEGACY_PHONE_FILES).includes(path),
    );
    expect(current).toEqual([
      ["hylla-spaces.json", { defaults: {}, autoSave: 500 }],
      ["hylla-settings.json", { defaults: {}, autoSave: 200 }],
    ]);
    expect(invoked).toEqual([]);
  });

  it("no store name or phone file carries the fork", () => {
    for (const { name, phoneFile } of Object.values(APP_STORES)) {
      expect(name).not.toMatch(FORKED_APP_NAME);
      expect(phoneFile).not.toMatch(FORKED_APP_NAME);
    }
  });
});

describe("a phone store the forked app saved", () => {
  const legacy = LEGACY_PHONE_FILES.settings;
  const current = APP_STORES.settings.phoneFile;

  beforeEach(onThePhone);

  it("is moved into the current file before the first read", async () => {
    disk.set(legacy, new Map([["theme", "nord"]]));
    const store = appStore("settings");
    expect(await store.get("theme")).toBe("nord");
    expect(disk.get(current)?.get("theme")).toBe("nord");
    expect(disk.get(legacy)?.size).toBe(0);
  });

  it("loses to a current file holding anything, and is emptied", async () => {
    disk.set(legacy, new Map([["theme", "nord"]]));
    disk.set(current, new Map([["theme", "dracula"]]));
    const store = appStore("settings");
    expect(await store.entries()).toEqual([["theme", "dracula"]]);
    expect(disk.get(legacy)?.size).toBe(0);
  });

  it("stays in the old file when the current file cannot be saved", async () => {
    disk.set(legacy, new Map([["theme", "nord"]]));
    failSaveOf = current;
    const store = appStore("settings");
    await expect(store.get("theme")).rejects.toBe("disk full");
    expect(disk.get(legacy)?.get("theme")).toBe("nord");
  });

  // The plugin auto-saves on every `set` after its debounce, so a carry whose
  // explicit save then fails (or that is killed first) can leave the current
  // file holding only part of the old one. The next launch must not treat that
  // part as the user's own current store and empty the old file.
  it("never empties the old file behind a current file a failed carry half-wrote", async () => {
    disk.set(
      legacy,
      new Map<string, unknown>([
        ["theme", "nord"],
        ["font", "mono"],
      ]),
    );
    disk.set(current, new Map([["theme", "nord"]]));
    const store = appStore("settings");
    await store.entries();
    const kept =
      (await store.get("font")) === "mono" ||
      disk.get(legacy)?.get("font") === "mono";
    expect(kept).toBe(true);
  });

  it("carries once: a key removed afterwards stays removed", async () => {
    disk.set(legacy, new Map([["theme", "nord"]]));
    const store = appStore("settings");
    await store.delete("theme");
    await store.save();
    expect(await appStore("settings").get("theme")).toBeUndefined();
  });
});
