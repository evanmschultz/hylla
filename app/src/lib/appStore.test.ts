import { beforeEach, describe, expect, it, vi } from "vitest";

const calls = vi.hoisted(() => ({
  invoked: [] as [string, unknown][],
  lazy: [] as [string, unknown][],
  phone: false,
  /** What each phone file holds on disk, by file name. */
  disk: new Map<string, Map<string, unknown>>(),
  failSaveOf: null as string | null,
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: unknown) => {
    calls.invoked.push([cmd, args]);
    return cmd === "hylla_app_store_get" ? null : [];
  },
}));
vi.mock("@tauri-apps/plugin-store", () => ({
  // A file-backed store: edits stay in memory until `save`, like the plugin.
  LazyStore: class {
    private readonly file: string;
    private readonly mem: Map<string, unknown>;
    constructor(file: string, options: unknown) {
      calls.lazy.push([file, options]);
      this.file = file;
      this.mem = new Map(calls.disk.get(file) ?? []);
    }
    async get(key: string) {
      return this.mem.get(key);
    }
    async set(key: string, value: unknown) {
      this.mem.set(key, value);
    }
    async delete(key: string) {
      return this.mem.delete(key);
    }
    async clear() {
      this.mem.clear();
    }
    async entries() {
      return [...this.mem.entries()];
    }
    async length() {
      return this.mem.size;
    }
    async save() {
      if (calls.failSaveOf === this.file) throw new Error("disk full");
      calls.disk.set(this.file, new Map(this.mem));
    }
  },
}));
vi.mock("@/modules/settings/settingsSheet", () => ({
  isPhoneBuild: () => calls.phone,
}));

const { APP_STORES, LEGACY_PHONE_FILES, appStore } = await import("./appStore");
const { FORKED_APP_NAME } = await import("./storageNames");

beforeEach(() => {
  calls.invoked = [];
  calls.lazy = [];
  calls.phone = false;
  calls.disk = new Map();
  calls.failSaveOf = null;
});

describe("app stores", () => {
  it("on the desktop, reach settings.db through the host and never a file", async () => {
    const store = appStore("aiSessions");
    await store.set("sessions", [1]);
    await store.delete("messages:a");
    await store.entries();
    expect(await store.get("activeId")).toBeUndefined();
    expect(calls.lazy).toEqual([]);
    expect(calls.invoked).toEqual([
      [
        "hylla_app_store_set",
        { store: "ai-sessions", key: "sessions", value: [1] },
      ],
      ["hylla_app_store_delete", { store: "ai-sessions", key: "messages:a" }],
      ["hylla_app_store_entries", { store: "ai-sessions" }],
      ["hylla_app_store_get", { store: "ai-sessions", key: "activeId" }],
    ]);
  });

  it("on the phone, keep each store in the phone's own file", () => {
    calls.phone = true;
    appStore("spaces");
    appStore("settings");
    expect(calls.lazy).toEqual([
      ["hylla-spaces.json", { defaults: {}, autoSave: 500 }],
      ["hylla-settings.json", { defaults: {}, autoSave: 200 }],
    ]);
    expect(calls.invoked).toEqual([]);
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

  beforeEach(() => {
    calls.phone = true;
  });

  it("is moved into the current file before the first read", async () => {
    calls.disk.set(legacy, new Map([["theme", "nord"]]));
    const store = appStore("settings");
    expect(await store.get("theme")).toBe("nord");
    expect(calls.disk.get(current)?.get("theme")).toBe("nord");
    expect(calls.disk.get(legacy)?.size).toBe(0);
  });

  it("loses to a current file holding anything, and is emptied", async () => {
    calls.disk.set(legacy, new Map([["theme", "nord"]]));
    calls.disk.set(current, new Map([["theme", "dracula"]]));
    const store = appStore("settings");
    expect(await store.entries()).toEqual([["theme", "dracula"]]);
    expect(calls.disk.get(legacy)?.size).toBe(0);
  });

  it("stays in the old file when the current file cannot be saved", async () => {
    calls.disk.set(legacy, new Map([["theme", "nord"]]));
    calls.failSaveOf = current;
    const store = appStore("settings");
    await expect(store.get("theme")).rejects.toThrow("disk full");
    expect(calls.disk.get(legacy)?.get("theme")).toBe("nord");
  });

  // The plugin auto-saves on every `set` after its debounce, so a carry whose
  // explicit save then fails (or that is killed first) can leave the current
  // file holding only part of the old one. The next launch must not treat that
  // part as the user's own current store and empty the old file.
  it("never empties the old file behind a current file a failed carry half-wrote", async () => {
    calls.disk.set(
      legacy,
      new Map<string, unknown>([
        ["theme", "nord"],
        ["font", "mono"],
      ]),
    );
    calls.disk.set(current, new Map([["theme", "nord"]]));
    const store = appStore("settings");
    await store.entries();
    const kept =
      (await store.get("font")) === "mono" ||
      calls.disk.get(legacy)?.get("font") === "mono";
    expect(kept).toBe(true);
  });

  it("carries once: a key removed afterwards stays removed", async () => {
    calls.disk.set(legacy, new Map([["theme", "nord"]]));
    const store = appStore("settings");
    await store.delete("theme");
    await store.save();
    expect(await appStore("settings").get("theme")).toBeUndefined();
  });
});
