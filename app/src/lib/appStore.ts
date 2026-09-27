import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { invoke } from "@tauri-apps/api/core";
import { LazyStore } from "@tauri-apps/plugin-store";

/**
 * The app's own stores. On the desktop each is one settings.db row, moved there
 * from the forked build's file once by the host (`src-tauri/src/app_store.rs`,
 * which lists the same names). The phone has no settings.db yet, so it keeps
 * each store in its own file.
 */
export const APP_STORES = {
  settings: { name: "settings", phoneFile: "hylla-settings.json" },
  spaces: {
    name: "spaces",
    phoneFile: "hylla-spaces.json",
    phoneAutoSave: 500,
  },
  aiSessions: { name: "ai-sessions", phoneFile: "hylla-ai-sessions.json" },
  aiTodos: { name: "ai-todos", phoneFile: "hylla-ai-todos.json" },
  aiAgents: { name: "ai-agents", phoneFile: "hylla-ai-agents.json" },
  aiSnippets: { name: "ai-snippets", phoneFile: "hylla-ai-snippets.json" },
} as const;

export type AppStoreId = keyof typeof APP_STORES;

/** The file the forked app kept each phone store in. Read only to carry it. */
export const LEGACY_PHONE_FILES: Readonly<Record<AppStoreId, string>> = {
  settings: "terax-settings.json",
  spaces: "terax-spaces.json",
  aiSessions: "terax-ai-sessions.json",
  aiTodos: "terax-ai-todos.json",
  aiAgents: "terax-ai-agents.json",
  aiSnippets: "terax-ai-snippets.json",
};

/**
 * Moves the forked app's phone store into the current file. The plugin
 * auto-saves on every `set`, so an interrupted carry can leave the current file
 * holding only part of the old one: every old key the current file lacks is
 * therefore copied in, a key it already holds keeps its current value, and the
 * old file is emptied only once the current one is saved holding every old key.
 * Emptying it then stops a key removed later from coming back.
 */
export async function carryLegacyPhoneFile(
  current: LazyStore,
  legacyFile: string,
): Promise<void> {
  const old = new LazyStore(legacyFile, { defaults: {}, autoSave: false });
  const entries = await old.entries();
  if (entries.length === 0) return;
  const held = new Set((await current.entries()).map(([key]) => key));
  for (const [key, value] of entries) {
    if (!held.has(key)) await current.set(key, value);
  }
  await current.save();
  await old.clear();
  await old.save();
}

export interface AppStore {
  get<T>(key: string): Promise<T | undefined>;
  set(key: string, value: unknown): Promise<void>;
  delete(key: string): Promise<boolean>;
  entries<T>(): Promise<[string, T][]>;
  /** A desktop write is stored when `set` returns; the phone's file flushes here. */
  save(): Promise<void>;
}

function desktopStore(store: string): AppStore {
  return {
    async get<T>(key: string) {
      const value = await invoke<T | null>("hylla_app_store_get", {
        store,
        key,
      });
      return value ?? undefined;
    },
    set: (key, value) =>
      invoke<void>("hylla_app_store_set", { store, key, value }),
    delete: (key) => invoke<boolean>("hylla_app_store_delete", { store, key }),
    entries: <T>() =>
      invoke<[string, T][]>("hylla_app_store_entries", { store }),
    save: async () => {},
  };
}

function phoneStore(
  file: string,
  legacyFile: string,
  autoSave: number,
): AppStore {
  const lazy = new LazyStore(file, { defaults: {}, autoSave });
  // Every call waits on the carry, so nothing reads the store before it holds
  // what the old file had. A failed carry fails every call this launch: the
  // store's memory may hold half of it, and the next launch retries clean.
  let carried: Promise<void> | null = null;
  const ready = () => {
    carried ??= carryLegacyPhoneFile(lazy, legacyFile);
    return carried;
  };
  return {
    async get<T>(key: string) {
      await ready();
      return lazy.get<T>(key);
    },
    async set(key, value) {
      await ready();
      return lazy.set(key, value);
    },
    async delete(key) {
      await ready();
      return lazy.delete(key);
    },
    async entries<T>() {
      await ready();
      return lazy.entries<T>();
    },
    async save() {
      await ready();
      return lazy.save();
    },
  };
}

export function appStore(id: AppStoreId): AppStore {
  const spec: { name: string; phoneFile: string; phoneAutoSave?: number } =
    APP_STORES[id];
  return isPhoneBuild()
    ? phoneStore(
        spec.phoneFile,
        LEGACY_PHONE_FILES[id],
        spec.phoneAutoSave ?? 200,
      )
    : desktopStore(spec.name);
}
