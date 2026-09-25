import { LazyStore } from "@tauri-apps/plugin-store";
import {
  RETRY_KEYS,
  type RetryDeclaration,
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
export async function loadRetryDeclaration(): Promise<RetryDeclaration> {
  try {
    const s = phoneStore();
    const keys = Object.values(RETRY_KEYS);
    const values = await Promise.all(keys.map((k) => s.get<unknown>(k)));
    const read = new Map<string, unknown>(keys.map((k, i) => [k, values[i]]));
    return readRetryPolicy((k) => read.get(k));
  } catch (e) {
    return {
      ok: false,
      problem: `the phone's settings could not be read: ${e instanceof Error ? e.message : String(e)}`,
    };
  }
}
