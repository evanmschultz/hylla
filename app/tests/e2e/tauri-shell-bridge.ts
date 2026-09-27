import type { Page } from "@playwright/test";

/** A native window the app asked the shell to open. */
export interface WindowRequest {
  readonly label: string;
  readonly url?: string;
}

/** Every `hylla_*` command the board issues, mapped to its HTTP route. */
export const KANBAN_ROUTES: Record<string, string> = {
  hylla_kanban_board: "GET /kanban_board",
  hylla_workflow_events: "GET /workflow_events",
  hylla_card_answer: "POST /card_answer",
};

/**
 * What the graph issues to reach a live canvas and its picker. Node detail is
 * absent: its GET carries a scope AND an id, which one spread arg cannot, so a
 * spec that selects a node gets a loud rejection rather than a wrong answer.
 */
export const GRAPH_ROUTES: Record<string, string> = {
  hylla_list_artifacts: "GET /artifacts",
  hylla_graph_view: "POST /graph_view query",
  hylla_graph_head: "GET /graph_head scope",
  hylla_graph_stats: "GET /graph_stats scope",
  hylla_enrichment_coverage: "GET /enrichment_coverage artifact",
  hylla_search: "POST /search query",
  hylla_ingest_choices: "GET /ingest_choices",
};

/**
 * The desktop layout row on the devserver's real settings.db. Opt-in: the row
 * is ONE per backend, shared by every spec, so a spec that maps these owns the
 * row for its run and resets it. Unmapped, the bridge keeps the row per test
 * context (see {@link savedLayout}).
 */
export const UI_LAYOUT_ROUTES: Record<string, string> = {
  hylla_ui_layout_get: "GET /ui_layout",
  hylla_ui_layout_set: "POST /ui_layout layout",
  hylla_ui_layout_reset: "DELETE /ui_layout",
};

/**
 * The GDD trust prompt's commands on the devserver's real settings.db. Opt-in:
 * the main window polls for requests on every screen, and the request table is
 * ONE per backend — unmapped, the bridge answers "none pending", so a request
 * one spec records never opens a dialog over another spec's page.
 */
export const TRUST_ROUTES: Record<string, string> = {
  hylla_trust_requests: "GET /trust_requests",
  hylla_trust_request_clear: "DELETE /trust_requests",
  hylla_trust_set: "POST /trust_set",
};

/** Where the bridge keeps the layout row when the spec did not map it to the backend. */
const PAGE_LAYOUT_KEY = "__e2e.ui.workbench";

/** The layout row the page last saved to the per-context store, or null. */
export async function savedLayout(page: Page): Promise<unknown> {
  return page.evaluate((key) => {
    const raw = window.localStorage.getItem(key);
    return raw === null ? null : JSON.parse(raw);
  }, PAGE_LAYOUT_KEY);
}

/** A store file the page reads at launch, as the store plugin would hold it. */
export interface SeededStore {
  readonly path: string;
  readonly entries: ReadonlyArray<readonly [string, unknown]>;
}

/** Every `set` the page made on the seeded store, in order. */
export async function seededStoreWrites(
  page: Page,
): Promise<Array<{ key: string; value: unknown }>> {
  return page.evaluate(
    () =>
      (
        window as unknown as {
          __e2eStoreWrites?: Array<{ key: string; value: unknown }>;
        }
      ).__e2eStoreWrites ?? [],
  );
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
 * @param store one store file to launch with; every other store starts empty.
 */
export async function installTauriShellBridge(
  page: Page,
  backend: string,
  routes: Record<string, string>,
  store: SeededStore | null = null,
): Promise<void> {
  await page.addInitScript(
    ([base, table, layoutKey, seeded]: [
      string,
      Record<string, string>,
      string,
      SeededStore | null,
    ]) => {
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

      // `GET <path>?<scalar args>` for a read, `DELETE <path>?<scalar args>`
      // for a removal, `POST <path>` with the whole arg object for a write —
      // which one a route takes is the leading verb. A third word names the ONE
      // arg the HTTP leg carries instead: the POST body, or, for a GET, a scope
      // or artifact ref spread into its query the way the client's own HTTP leg
      // spreads it.
      const toQuery = (url: URL, query: Record<string, unknown>) => {
        // The invoke bridge snake_cases arg names on the way to Rust; the HTTP
        // routes take the same snake_case, so the shim must do it too.
        for (const [k, v] of Object.entries(query))
          if (v !== undefined && v !== null && typeof v !== "object")
            url.searchParams.set(
              k.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`),
              String(v),
            );
      };
      const call = async (spec: string, args: Record<string, unknown>) => {
        const [verb, path, only] = spec.split(" ");
        const url = new URL(path, `http://${base}`);
        if (verb === "DELETE") toQuery(url, args);
        if (verb === "POST" || verb === "DELETE") {
          const body =
            verb === "DELETE"
              ? undefined
              : only === undefined
                ? (args.request ?? args)
                : args[only];
          const res = await fetch(url, {
            method: verb,
            headers:
              body === undefined
                ? undefined
                : { "content-type": "application/json" },
            body: body === undefined ? undefined : JSON.stringify(body),
          });
          if (!res.ok) throw new Error(`${res.status} ${path}`);
          return res.status === 204 ? null : res.json();
        }
        let query: Record<string, unknown> = args;
        if (only !== undefined) {
          const ref = args[only] as
            | null
            | string
            | { Artifact?: Record<string, unknown> }
            | Record<string, unknown>;
          query =
            ref === null || typeof ref !== "object"
              ? {}
              : ((ref as { Artifact?: Record<string, unknown> }).Artifact ??
                ref);
        }
        toQuery(url, query);
        const res = await fetch(url);
        if (!res.ok) throw new Error(`${res.status} ${path}`);
        return res.json();
      };

      // Recorded rather than refused, so a spec can prove the app asked for
      // no second window instead of watching a call fail.
      const windowRequests: Array<{ label: string; url?: string }> = [];
      (w as unknown as Record<string, unknown>).__hyllaWindowRequests =
        windowRequests;

      // The seeded store answers under its own resource id; the rest keep the
      // null id every other store gets, and stay empty.
      const SEEDED_RID = 7_700_001;
      const seededValues = new Map<string, unknown>(seeded?.entries ?? []);
      const storeWrites: Array<{ key: string; value: unknown }> = [];
      (w as unknown as Record<string, unknown>).__e2eStoreWrites = storeWrites;
      const seededStore = (cmd: string, args: Record<string, unknown>) => {
        if (seeded === null) return undefined;
        if (cmd === "plugin:store|load" || cmd === "plugin:store|get_store")
          return args.path === seeded.path ? SEEDED_RID : undefined;
        if (args.rid !== SEEDED_RID) return undefined;
        switch (cmd) {
          case "plugin:store|entries":
            return [...seededValues.entries()];
          case "plugin:store|keys":
            return [...seededValues.keys()];
          case "plugin:store|values":
            return [...seededValues.values()];
          case "plugin:store|get":
            return [
              seededValues.get(args.key as string) ?? null,
              seededValues.has(args.key as string),
            ];
          case "plugin:store|has":
            return seededValues.has(args.key as string);
          case "plugin:store|length":
            return seededValues.size;
          case "plugin:store|set":
            seededValues.set(args.key as string, args.value);
            storeWrites.push({ key: args.key as string, value: args.value });
            return null;
          case "plugin:store|delete":
            return seededValues.delete(args.key as string);
          default:
            return null;
        }
      };

      const callbacks = new Map<number, (data: unknown) => unknown>();
      w.__TAURI_INTERNALS__.invoke = async (
        cmd: string,
        args: Record<string, unknown>,
      ) => {
        const spec = table[cmd];
        if (spec !== undefined) return call(spec, args ?? {});
        const fromSeeded = seededStore(cmd, args ?? {});
        if (fromSeeded !== undefined) return fromSeeded;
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
          // One row per test context, surviving a reload like the real one.
          // The devserver's row is shared by every spec running at once, so it
          // is used only where a spec maps UI_LAYOUT_ROUTES.
          case "hylla_ui_layout_get": {
            const raw = window.localStorage.getItem(layoutKey);
            return raw === null ? null : JSON.parse(raw);
          }
          case "hylla_ui_layout_set":
            window.localStorage.setItem(layoutKey, JSON.stringify(args.layout));
            return null;
          case "hylla_ui_layout_reset": {
            const had = window.localStorage.getItem(layoutKey) !== null;
            window.localStorage.removeItem(layoutKey);
            return had;
          }
          // Unmapped: none pending for this context (see TRUST_ROUTES).
          case "hylla_trust_requests":
            return [];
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
    [backend, routes, PAGE_LAYOUT_KEY, store] as [
      string,
      Record<string, string>,
      string,
      SeededStore | null,
    ],
  );
}
