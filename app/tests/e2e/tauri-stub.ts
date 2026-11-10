import type { Page } from "@playwright/test";
import { installPageRecovery, RECOVERY_HANDLER } from "./recovery-store";
import { noticesUndeclared } from "./tauri-shell-bridge";

/**
 * The minimal Tauri v2 bridge `index.html` needs to mount in a plain Chromium tab.
 *
 * WHY A SPEC NEEDS THIS AT ALL: the workspace shell is a TAURI surface. `main.tsx`, the theme
 * provider and the terminal session hooks call `window.__TAURI_INTERNALS__` unconditionally on
 * mount, so without a bridge the first screen throws in `FileExplorer` and `#root` stays empty.
 * `graph.html` / `kanban.html` mount their own roots and need none of this.
 *
 * WHAT IT COSTS, and it is load-bearing for what a spec may claim: with this installed,
 * `isTauriRuntime()` is TRUE, so `createHyllaClient()` takes the TAURI transport and every Hylla
 * call goes to `invoke` — which answers `null` here for every call it does not name. **A spec using this stub therefore cannot
 * assert anything about a real backend answer on the workspace shell.** Assert reach and render;
 * prove backend behaviour with the narrow instrument instead (HYLLA.md §9).
 *
 * It papers over no app code: this is page-context JS only, exactly what Tauri's own test docs
 * recommend (`@tauri-apps/api/mocks`).
 */
export async function installTauriStub(page: Page): Promise<void> {
  await installPageRecovery(page);
  const given: [ReturnType<typeof noticesUndeclared>, string] = [
    noticesUndeclared(),
    RECOVERY_HANDLER,
  ];
  await page.addInitScript(([notices, recoveryHandler]) => {
    const w = window as unknown as {
      __TAURI_INTERNALS__?: Record<string, unknown>;
      __TAURI_EVENT_PLUGIN_INTERNALS__?: Record<string, unknown>;
    };
    w.__TAURI_INTERNALS__ = w.__TAURI_INTERNALS__ ?? {};
    w.__TAURI_EVENT_PLUGIN_INTERNALS__ =
      w.__TAURI_EVENT_PLUGIN_INTERNALS__ ?? {};
    w.__TAURI_INTERNALS__.metadata = {
      currentWindow: { label: "main" },
      currentWebview: { windowLabel: "main", label: "main" },
    };
    const callbacks = new Map<number, (data: unknown) => unknown>();
    // Every app store starts empty and keeps what the page writes, as the
    // bridge's do (`installTauriShellBridge`); a flat `null` for its entries
    // breaks the spaces, sessions and agents stores' boot.
    const appStores = new Map<string, Map<string, unknown>>();
    const appStore = (cmd: string, args: Record<string, unknown>) => {
      const name = args.store as string;
      const values = appStores.get(name) ?? new Map<string, unknown>();
      appStores.set(name, values);
      const key = args.key as string;
      switch (cmd) {
        case "hylla_app_store_entries":
          return [...values.entries()];
        case "hylla_app_store_get":
          return values.get(key) ?? null;
        case "hylla_app_store_set":
          values.set(key, args.value);
          return null;
        case "hylla_app_store_delete":
          return values.delete(key);
        default:
          throw new Error(`e2e stub has no app store command ${cmd}`);
      }
    };
    // The store plugin shapes its replies per-command (arrays for entries/keys/values, a
    // [value, exists] tuple for get); a flat `null` breaks destructuring on mount.
    w.__TAURI_INTERNALS__.invoke = async (
      cmd: string,
      args?: Record<string, unknown>,
    ) => {
      if (cmd.startsWith("hylla_app_store_")) return appStore(cmd, args ?? {});
      // The page starts the recovery store on mount; a `null` load reads as a
      // store that never opened. This context's own store answers instead
      // (`recovery-store.ts`), as the bridge's does.
      if (cmd.startsWith("hylla_recovery_")) {
        const handler = (w as unknown as Record<string, unknown>)[
          recoveryHandler
        ] as
          | ((cmd: string, args: Record<string, unknown>) => unknown)
          | undefined;
        if (handler === undefined)
          throw new Error("e2e stub: the recovery store is not installed");
        return handler(cmd, args ?? {});
      }
      switch (cmd) {
        case "plugin:store|entries":
        case "plugin:store|keys":
        case "plugin:store|values":
          return [];
        case "plugin:store|get":
          return [null, false];
        case "plugin:store|length":
          return 0;
        case "plugin:store|has":
          return false;
        // The main window's trust prompt polls this; none pending here.
        case "hylla_trust_requests":
          return [];
        // The main window's notices poll reads this; no row declared here.
        case "hylla_notices_get":
          return notices;
        // The bell reads the notices the desktop keeps; none kept here.
        case "hylla_bell_list":
          return [];
        // This page starts no shell (`pty_open` answers null), so the
        // terminal service holds none.
        case "pty_sessions":
          return [];
        // `Detached` in src-tauri/src/modules/pty/mod.rs: no shell is live
        // and none was closed. `stopped` is the desktop's word when it cannot
        // tell a restart, and here there is nothing to tell.
        case "pty_detach_all":
        case "pty_shells_read":
          return { live: [], closed: [], ended: "stopped" };
        // `WatchLeaseResponse` (src/modules/explorer/lib/watch.ts): the
        // desktop takes every watch asked for and lets each go when asked.
        case "fs_watch_add":
          return {
            outcomes: (
              (args?.leaseRequests as Array<{
                requestId: string;
                leaseId: string;
                path: string;
              }>) ?? []
            ).map((r) => ({
              requestId: r.requestId,
              leaseId: r.leaseId,
              status: "accepted",
              canonical: r.path,
              message: null,
            })),
          };
        case "fs_watch_remove":
          return {
            outcomes: (
              (args?.leaseReleases as Array<{ leaseId: string }>) ?? []
            ).map((r) => ({
              requestId: null,
              leaseId: r.leaseId,
              status: "accepted",
              canonical: null,
              message: null,
            })),
          };
        // No project is open, and this page opens none.
        case "hylla_open_project":
          return { project: null };
        case "hylla_open_project_set":
          throw { error: "this page opens no project", choose_project: true };
        default:
          return null;
      }
    };
    w.__TAURI_INTERNALS__.transformCallback = (
      callback?: (data: unknown) => unknown,
      once = false,
    ) => {
      const id = Math.floor(Math.random() * 2 ** 31);
      callbacks.set(id, (data: unknown) => {
        if (once) callbacks.delete(id);
        return callback?.(data);
      });
      return id;
    };
    w.__TAURI_INTERNALS__.unregisterCallback = (id: number) =>
      callbacks.delete(id);
    w.__TAURI_INTERNALS__.runCallback = (id: number, data: unknown) =>
      callbacks.get(id)?.(data);
    w.__TAURI_INTERNALS__.callbacks = callbacks;
    w.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener = () => {};
  }, given);
}
