import { beforeEach, describe, expect, it, vi } from "vitest";

const calls = vi.hoisted(() => ({
  invoked: [] as [string, unknown][],
  lazy: [] as [string, unknown][],
  phone: false,
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: unknown) => {
    calls.invoked.push([cmd, args]);
    return cmd === "hylla_app_store_get" ? null : [];
  },
}));
vi.mock("@tauri-apps/plugin-store", () => ({
  LazyStore: class {
    constructor(file: string, options: unknown) {
      calls.lazy.push([file, options]);
    }
    async set() {}
  },
}));
vi.mock("@/modules/settings/settingsSheet", () => ({
  isPhoneBuild: () => calls.phone,
}));

const { APP_STORES, appStore } = await import("./appStore");

beforeEach(() => {
  calls.invoked = [];
  calls.lazy = [];
  calls.phone = false;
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

  it("on the phone, keep the phone's own file", () => {
    calls.phone = true;
    appStore("spaces");
    appStore("settings");
    expect(calls.lazy).toEqual([
      ["terax-spaces.json", { defaults: {}, autoSave: 500 }],
      ["terax-settings.json", { defaults: {}, autoSave: 200 }],
    ]);
    expect(calls.invoked).toEqual([]);
  });

  it("no desktop store name carries the fork", () => {
    for (const { name } of Object.values(APP_STORES)) {
      expect(name).not.toMatch(/terax/i);
    }
  });
});
