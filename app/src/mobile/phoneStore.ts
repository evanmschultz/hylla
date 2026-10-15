import { LazyStore } from "@tauri-apps/plugin-store";
import {
  ALIVE_KEY,
  type LinkDeclaration,
  PATH_KEY,
  RETRY_KEYS,
  readAliveCheck,
  readPathCheck,
  readRetryPolicy,
} from "./reconnect";

// Constructed on first use: the store plugin is the only IPC the mobile shell
// answers, and nothing may reach it before the app mounts.
let store: LazyStore | null = null;

/** `hylla-mobile.json`: the phone's own declarations, never the desktop's. */
export function phoneStore(): LazyStore {
  store ??= new LazyStore("hylla-mobile.json", {
    defaults: {},
    autoSave: false,
  });
  return store;
}

/** A store that cannot be read declares nothing, and says why. */
export async function loadLinkDeclaration(): Promise<LinkDeclaration> {
  try {
    const s = phoneStore();
    const keys = [...Object.values(RETRY_KEYS), ALIVE_KEY, PATH_KEY];
    const values = await Promise.all(keys.map((k) => s.get<unknown>(k)));
    const read = new Map<string, unknown>(keys.map((k, i) => [k, values[i]]));
    const get = (k: string) => read.get(k);
    return {
      retry: readRetryPolicy(get),
      alive: readAliveCheck(get),
      path: readPathCheck(get),
    };
  } catch (e) {
    const problem = `this device's settings could not be read: ${e instanceof Error ? e.message : String(e)}`;
    return {
      retry: { ok: false, problem },
      alive: { ok: false, problem },
      path: { ok: false, problem },
    };
  }
}
