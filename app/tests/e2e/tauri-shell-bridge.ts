import type { Page } from "@playwright/test";

/** A native window the app asked the shell to open. */
export interface WindowRequest {
  readonly label: string;
  readonly url?: string;
}

/** Every native window the page has asked for, in order. */
export async function windowRequests(page: Page): Promise<WindowRequest[]> {
  return page.evaluate(
    () =>
      (window as unknown as { __hyllaWindowRequests?: WindowRequest[] })
        .__hyllaWindowRequests ?? [],
  );
}

/**
 * The terminal shell calls `window.__TAURI_INTERNALS__` unconditionally on
 * mount, so a bare Chromium tab renders an empty `#root`. This installs the
 * minimal shell stub — and, because the stub's mere PRESENCE flips
 * `isTauriRuntime()` and routes the Hylla client onto the `invoke` leg, it also
 * bridges the caller's `hylla_*` commands onto the devserver's own HTTP routes.
 *
 * A TRANSPORT shim, never a data fixture: every byte comes from the live
 * backend, and an unmapped `hylla_*` command REJECTS so the bridge can never
 * silently answer `null` for a call it does not implement.
 *
 * @param routes one entry per `hylla_*` command the surface under test issues,
 *   receiving the invoke args and the `http` helpers bound to the backend.
 */
export async function installTauriShellBridge(
  page: Page,
  backend: string,
  routes: Record<string, string>,
): Promise<void> {
  await page.addInitScript(
    ([base, table]: [string, Record<string, string>]) => {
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

      // `GET <path>?<scalar args>` for a read, `POST <path>` with the whole arg
      // object for a write — which one a route takes is the leading verb.
      const call = async (spec: string, args: Record<string, unknown>) => {
        const [verb, path] = spec.split(" ");
        const url = new URL(path, `http://${base}`);
        if (verb === "POST") {
          const res = await fetch(url, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify(args.request ?? args),
          });
          if (!res.ok) throw new Error(`${res.status} ${path}`);
          return res.json();
        }
        // The invoke bridge snake_cases arg names on the way to Rust; the HTTP
        // routes take the same snake_case, so the shim must do it too.
        for (const [k, v] of Object.entries(args))
          if (v !== undefined && v !== null && typeof v !== "object")
            url.searchParams.set(
              k.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`),
              String(v),
            );
        const res = await fetch(url);
        if (!res.ok) throw new Error(`${res.status} ${path}`);
        return res.json();
      };

      // A browser cannot open a second native window, so the request is
      // recorded for the spec to open itself — the desktop app's own route to
      // the graph and the board, asserted rather than skipped.
      const windowRequests: Array<{ label: string; url?: string }> = [];
      (w as unknown as Record<string, unknown>).__hyllaWindowRequests =
        windowRequests;

      const callbacks = new Map<number, (data: unknown) => unknown>();
      w.__TAURI_INTERNALS__.invoke = async (
        cmd: string,
        args: Record<string, unknown>,
      ) => {
        const spec = table[cmd];
        if (spec !== undefined) return call(spec, args ?? {});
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
          // A browser has no keychain, so every slot is genuinely absent. The
          // bare `null` the default arm returns is a DIFFERENT answer — not
          // "no key" but "no answer" — and the frontend rightly rejects it.
          case "secrets_get":
            return null;
          case "secrets_get_all":
            return ((args?.accounts as string[]) ?? []).map(() => null);
          case "plugin:window|get_all_windows":
            return ["main", ...windowRequests.map((r) => r.label)];
          case "plugin:webview|create_webview_window": {
            const options = args?.options as { label: string; url?: string };
            windowRequests.push({ label: options.label, url: options.url });
            return null;
          }
          default:
            if (cmd.startsWith("hylla_"))
              throw new Error(`e2e bridge has no route for ${cmd}`);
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
    },
    [backend, routes] as [string, Record<string, string>],
  );
}
