import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { invoke } from "@tauri-apps/api/core";
import { LazyStore } from "@tauri-apps/plugin-store";

/**
 * The app's own stores. On the desktop each is one settings.db row, moved there
 * from the forked build's file once by the host (`src-tauri/src/app_store.rs`,
 * which lists the same names). The phone has no settings.db yet, so it keeps
 * its own store file under the name it has always had.
 */
export const APP_STORES = {
  settings: { name: "settings", phoneFile: "terax-settings.json" },
  spaces: {
    name: "spaces",
    phoneFile: "terax-spaces.json",
    phoneAutoSave: 500,
  },
  aiSessions: { name: "ai-sessions", phoneFile: "terax-ai-sessions.json" },
  aiTodos: { name: "ai-todos", phoneFile: "terax-ai-todos.json" },
  aiAgents: { name: "ai-agents", phoneFile: "terax-ai-agents.json" },
  aiSnippets: { name: "ai-snippets", phoneFile: "terax-ai-snippets.json" },
} as const;

export type AppStoreId = keyof typeof APP_STORES;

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

function phoneStore(file: string, autoSave: number): AppStore {
  const lazy = new LazyStore(file, { defaults: {}, autoSave });
  return {
    get: (key) => lazy.get(key),
    set: (key, value) => lazy.set(key, value),
    delete: (key) => lazy.delete(key),
    entries: () => lazy.entries(),
    save: () => lazy.save(),
  };
}

export function appStore(id: AppStoreId): AppStore {
  const spec: { name: string; phoneFile: string; phoneAutoSave?: number } =
    APP_STORES[id];
  return isPhoneBuild()
    ? phoneStore(spec.phoneFile, spec.phoneAutoSave ?? 200)
    : desktopStore(spec.name);
}
