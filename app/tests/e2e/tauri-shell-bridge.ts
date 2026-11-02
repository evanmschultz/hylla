import { readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";

/** One entry of `pty_list_shells`, as the desktop serialises it. */
interface ShellInfo {
  readonly name: string;
  readonly path: string;
  readonly integrated: boolean;
}

/**
 * This host's shells, read from the file the desktop's own `pty_list_shells`
 * reads and filtered the same way: login shell first, then `/etc/shells`, only
 * paths that exist, zsh, bash and fish marked integrated. A host with no
 * `/etc/shells` gets `null`, and the bridge then refuses the command loudly
 * rather than inventing a list.
 */
function hostShells(): ShellInfo[] | null {
  let listed: string;
  try {
    listed = readFileSync("/etc/shells", "utf8");
  } catch {
    return null;
  }
  const candidates = [
    process.env.SHELL ?? "",
    ...listed
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => l !== "" && !l.startsWith("#")),
  ];
  const seen = new Set<string>();
  const shells: ShellInfo[] = [];
  for (const path of candidates) {
    if (path === "" || seen.has(path)) continue;
    seen.add(path);
    try {
      if (!statSync(path).isFile()) continue;
    } catch {
      continue;
    }
    const name = path.slice(path.lastIndexOf("/") + 1);
    shells.push({
      name,
      path,
      integrated: name === "zsh" || name === "bash" || name === "fish",
    });
  }
  return shells;
}

/**
 * What the desktop's `hylla_notices_get` answers when no Notices row is
 * declared: no choices, and the shipped ones read from the seed file the
 * desktop compiles in. With no row the main window schedules no board poll.
 *
 * WHY NO ROW: the Notices choices are a desktop-only command with no devserver
 * route, and a declared cadence would have every page poll the shared board
 * and post notices no bridge carries.
 */
export function noticesUndeclared(): { notices: null; shipped: unknown } {
  const seed = join(
    import.meta.dirname,
    "../../../crates/hylla-settings/seed/notices.json",
  );
  return { notices: null, shipped: JSON.parse(readFileSync(seed, "utf8")) };
}

/** A native window the app asked the shell to open. */
export interface WindowRequest {
  readonly label: string;
  readonly url?: string;
}

/** Attachment calls keep the real backend's folder rules and upload protocol. */
export const ATTACHMENT_ROUTES: Record<string, string> = {
  hylla_attachment_place: "GET /attachment_place",
  hylla_attachment_place_choose: "POST /attachment_place_choose",
  hylla_attachment_save: "POST /attachment_save",
};

/** Every `hylla_*` command the board issues, mapped to its HTTP route. */
export const KANBAN_ROUTES: Record<string, string> = {
  ...ATTACHMENT_ROUTES,
  hylla_kanban_board: "GET /kanban_board",
  hylla_kanban_board_mark: "GET /kanban_board_mark",
  hylla_kanban_board_since: "POST /kanban_board_since",
  hylla_kanban_card: "GET /kanban_card",
  hylla_kanban_archived: "POST /kanban_archived",
  hylla_board_sync_settings: "GET /board_sync_settings",
  hylla_board_archived_lane: "POST /board_archived_lane",
  hylla_board_sub_cards: "POST /board_sub_cards",
  hylla_card_reparent: "POST /card_reparent",
  hylla_card_restore: "POST /card_restore",
  hylla_workflow_events: "GET /workflow_events",
  hylla_card_answer: "POST /card_answer",
  hylla_card_delete: "POST /card_delete",
  hylla_card_move: "POST /card_move",
  hylla_card_archive: "POST /card_archive",
  hylla_card_create: "POST /card_create",
  hylla_card_comment: "POST /card_comment",
};

/**
 * What the graph issues to reach a live canvas and its picker. Node detail is
 * absent: its GET carries a scope AND an id, which one spread arg cannot, so a
 * spec that selects a node gets a loud rejection rather than a wrong answer.
 */
export const GRAPH_ROUTES: Record<string, string> = {
  hylla_graph_reads_settings: "FIXTURE graph_reads",
  hylla_graph_view_register: "SHELL graph_register",
  hylla_graph_view_cancel: "SHELL graph_cancel",
  hylla_list_artifacts: "GET /artifacts",
  hylla_graph_view: "POST /graph_view query",
  hylla_graph_view_compact: "POST /graph_view_compact query",
  hylla_graph_window: "POST /graph_window query",
  hylla_graph_head: "GET /graph_head scope",
  hylla_graph_stats: "GET /graph_stats scope",
  hylla_enrichment_coverage: "GET /enrichment_coverage artifact",
  hylla_search: "POST /search query",
  hylla_ingest_choices: "GET /ingest_choices",
};

/**
 * What every settings view issues on mount: the rows that differ from the
 * shipped defaults, and the reset its notice offers.
 */
export const SHIPPED_DEFAULTS_ROUTES: Record<string, string> = {
  hylla_shipped_differences: "GET /shipped_differences",
  hylla_shipped_reset: "POST /shipped_reset",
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

/** An app store (`src/lib/appStore.ts`) the page reads at launch, as settings.db would hold it. */
export interface SeededStore {
  readonly store: string;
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
 * A TRANSPORT shim for `hylla_*` commands: every byte of a mapped one comes
 * from the live backend, and an unmapped `hylla_*` command REJECTS, so the
 * bridge never silently answers `null` for a `hylla_*` call it does not
 * implement. The desktop-only commands below it answer in the desktop's own
 * shape for a page that starts no shell and opens no project. Any OTHER
 * command it does not name still answers `null`, which a real desktop never
 * sends for most of them.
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
    ([base, table, layoutKey, seeded, shells, notices, graphReads]: [
      string,
      Record<string, string>,
      string,
      SeededStore | null,
      ShellInfo[] | null,
      ReturnType<typeof noticesUndeclared>,
      { registration_lease_ms: number; registration_max_inflight: number },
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
      const answer = async (res: Response, path: string) => {
        if (!res.ok) {
          const text = await res.text();
          let body: unknown;
          try {
            body = JSON.parse(text);
          } catch {
            throw new Error(`${res.status} ${path}: ${text}`);
          }
          // Tauri rejects with the refusal object, not an HTTP status string.
          // The client needs its typed flags to offer the folder picker.
          if (
            typeof body === "object" &&
            body !== null &&
            typeof (body as { error?: unknown }).error === "string"
          )
            throw body;
          throw new Error(`${res.status} ${path}: ${text}`);
        }
        return res.status === 204 ? null : res.json();
      };
      // HTTP has no native registration table. Keep that shell boundary local;
      // graph payloads and typed refusals still come from the real HTTP reader.
      const graphRequests = new Map<
        string,
        { deadline: number; controller: AbortController; started: boolean }
      >();
      const call = async (
        spec: string,
        args: Record<string, unknown>,
        signal?: AbortSignal,
      ) => {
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
            signal,
            headers:
              body === undefined
                ? undefined
                : { "content-type": "application/json" },
            body: body === undefined ? undefined : JSON.stringify(body),
          });
          return answer(res, path);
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
        return answer(res, path);
      };

      // Recorded rather than refused, so a spec can prove the app asked for
      // no second window instead of watching a call fail.
      const windowRequests: Array<{ label: string; url?: string }> = [];
      (w as unknown as Record<string, unknown>).__hyllaWindowRequests =
        windowRequests;

      // Every app store the page opens starts empty, except the seeded one.
      // Writes to the seeded store are recorded so a spec can read them back.
      const appStores = new Map<string, Map<string, unknown>>();
      if (seeded !== null) appStores.set(seeded.store, new Map(seeded.entries));
      const storeWrites: Array<{ key: string; value: unknown }> = [];
      (w as unknown as Record<string, unknown>).__e2eStoreWrites = storeWrites;
      const appStore = (cmd: string, args: Record<string, unknown>) => {
        if (!cmd.startsWith("hylla_app_store_")) return undefined;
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
            if (name === seeded?.store)
              storeWrites.push({ key, value: args.value });
            return null;
          case "hylla_app_store_delete":
            return values.delete(key);
          default:
            return undefined;
        }
      };

      const callbacks = new Map<number, (data: unknown) => unknown>();
      const bellKept = new Map<string, Record<string, unknown>>();
      w.__TAURI_INTERNALS__.invoke = async (
        cmd: string,
        payload:
          | Record<string, unknown>
          | Uint8Array<ArrayBuffer>
          | ArrayBuffer = {},
        options?: { headers?: HeadersInit },
      ) => {
        if (cmd === "hylla_attachment_save" && table[cmd] !== undefined) {
          if (
            !(payload instanceof Uint8Array || payload instanceof ArrayBuffer)
          )
            throw new Error("e2e bridge: attachment_save requires raw bytes");
          // SAVE_PART_HEADER in src/lib/hylla/client.ts, also PART_HEADER on
          // the desktop: the HTTP leg carries this same JSON in its query.
          const part = new Headers(options?.headers).get("x-hylla-part");
          if (part === null)
            throw new Error("e2e bridge: attachment_save needs x-hylla-part");
          const url = new URL("/attachment_save", `http://${base}`);
          url.searchParams.set("part", part);
          const res = await fetch(url, {
            method: "POST",
            headers: { "content-type": "application/octet-stream" },
            body: payload,
          });
          return answer(res, "/attachment_save");
        }
        if (payload instanceof Uint8Array || payload instanceof ArrayBuffer)
          throw new Error(`e2e bridge: ${cmd} has no raw-byte route`);
        const args = payload;
        const spec = table[cmd];
        if (spec === "FIXTURE graph_reads") return graphReads;
        if (spec === "SHELL graph_register" || spec === "SHELL graph_cancel") {
          const id = args.requestId;
          if (typeof id !== "string" || id.length === 0)
            throw new Error("Graph request id must not be empty");
          const registered = graphRequests.get(id);
          if (spec === "SHELL graph_cancel") {
            if (!registered) throw new Error(`Unknown graph request id: ${id}`);
            registered.controller.abort();
            graphRequests.delete(id);
          } else if (!registered) {
            graphRequests.set(id, {
              deadline: Date.now() + graphReads.registration_lease_ms,
              controller: new AbortController(),
              started: false,
            });
          }
          return null;
        }
        if (
          spec !== undefined &&
          [
            "hylla_graph_window",
            "hylla_graph_view_compact",
            "hylla_graph_view",
          ].includes(cmd)
        ) {
          const id = args.requestId as string;
          const registered = graphRequests.get(id);
          if (!registered) throw new Error(`Unknown graph request id: ${id}`);
          if (registered.started)
            throw new Error(`Graph request already started: ${id}`);
          if (Date.now() >= registered.deadline) {
            graphRequests.delete(id);
            throw new Error("Graph registration lease expired");
          }
          registered.started = true;
          try {
            return await call(spec, args, registered.controller.signal);
          } finally {
            graphRequests.delete(id);
          }
        }
        if (spec !== undefined) return call(spec, args ?? {});
        const fromStore = appStore(cmd, args ?? {});
        if (fromStore !== undefined) return fromStore;
        // The desktop serves none of the in-app AI chat's commands, so the
        // bridge refuses them in the desktop's own words.
        if (
          cmd.startsWith("secrets_") ||
          cmd.startsWith("ai_http_") ||
          cmd === "lm_ping"
        )
          throw new Error(`Command ${cmd} not found`);
        switch (cmd) {
          case "pty_list_shells":
            if (shells === null)
              throw new Error("e2e bridge: this host has no /etc/shells");
            return shells;
          // What the desktop answers everywhere but Windows.
          case "wsl_list_distros":
            return [];
          // `WatchLeaseResponse` (src/modules/explorer/lib/watch.ts): the
          // desktop takes every watch asked for and lets each go when asked.
          case "fs_watch_add":
            return {
              outcomes: (
                args.leaseRequests as Array<{
                  requestId: string;
                  leaseId: string;
                  path: string;
                }>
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
                (args.leaseReleases as Array<{ leaseId: string }>) ?? []
              ).map((r) => ({
                requestId: null,
                leaseId: r.leaseId,
                status: "accepted",
                canonical: null,
                message: null,
              })),
            };
          // This page starts no shell (`pty_open` answers null below), so the
          // terminal service the bridge stands in for holds none.
          case "pty_sessions":
            return [];
          // `Detached` in src-tauri/src/modules/pty/mod.rs: no shell is live
          // and none was closed. `stopped` is the desktop's word when it
          // cannot tell a restart, and here there is nothing to tell.
          case "pty_detach_all":
          case "pty_shells_read":
            return { live: [], closed: [], ended: "stopped" };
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
          // No Notices row for this context (see noticesUndeclared).
          case "hylla_notices_get":
            return notices;
          // The bell's kept notices are a desktop-only command with no
          // devserver route (proven against work.db in src-tauri/src/bell.rs
          // and the real-app tier): this page keeps them for itself, so a
          // notice a spec sends stays shown as it does on the desktop.
          case "hylla_bell_list":
            return [...bellKept.values()];
          case "hylla_bell_add": {
            const notice = args.notice as { id: string };
            const kept = {
              ...notice,
              shellPid: null,
              at: new Date().toISOString(),
            };
            bellKept.set(notice.id, kept);
            return kept;
          }
          case "hylla_bell_read":
          case "hylla_bell_clear": {
            let n = 0;
            for (const id of args.ids as string[]) {
              const kept = bellKept.get(id);
              if (kept === undefined) continue;
              n++;
              if (cmd === "hylla_bell_clear") bellKept.delete(id);
              else bellKept.set(id, { ...kept, read: true });
            }
            return n;
          }
          // The devserver's open project is ONE row per backend, shared by
          // every spec running at once, so no page opens one: none is open,
          // and a folder the page offers is refused as the desktop refuses a
          // folder it opens no project for.
          case "hylla_open_project":
            return { project: null };
          case "hylla_open_project_set":
            throw {
              error: `e2e bridge opens no project (offered ${String(args?.dir)})`,
              choose_project: true,
            };
          // The desktop's terminal registers an installed font's file because
          // WKWebView's detached canvas draws only fonts macOS ships. This
          // page's canvas draws every installed font already, which is what
          // `system: true` tells the terminal, so it asks for no file.
          case "installed_font_family":
            return { family: String(args.name), system: true, bold: true };
          case "installed_font_face":
            throw new Error(
              `e2e bridge serves no font file (asked for ${String(args.family)})`,
            );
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
    [
      backend,
      routes,
      PAGE_LAYOUT_KEY,
      store,
      hostShells(),
      noticesUndeclared(),
      JSON.parse(
        readFileSync(
          join(
            import.meta.dirname,
            "../../../crates/hylla-settings/seed/graph_reads.json",
          ),
          "utf8",
        ),
      ),
    ] as [
      string,
      Record<string, string>,
      string,
      SeededStore | null,
      ShellInfo[] | null,
      ReturnType<typeof noticesUndeclared>,
      { registration_lease_ms: number; registration_max_inflight: number },
    ],
  );
  await carryOriginlessFromAnotherPage(page, backend);
}

/**
 * The bridge stands in for Tauri IPC, which carries no web `Origin`. A page
 * served from an origin the devserver was not started with (the phone's own
 * Vite, on a port each worker picks) would have every bridged POST refused by
 * the devserver's CORS gate, reads that take a body among them. Those calls
 * are sent on from the test process instead, without the page's `Origin`, as
 * IPC would carry them; a page on the declared origin is left to the gate.
 */
async function carryOriginlessFromAnotherPage(
  page: Page,
  backend: string,
): Promise<void> {
  const declared = process.env.HYLLA_E2E_VITE_ORIGIN;
  // Callers pass the address bare (`127.0.0.1:4952`) or as a URL.
  const base = new URL(backend.includes("://") ? backend : `http://${backend}`)
    .origin;
  await page.route(
    (url) => url.origin === base,
    async (route) => {
      const request = route.request();
      const origin = request.headers().origin;
      const safe = ["GET", "HEAD", "OPTIONS"].includes(request.method());
      const declaredOrigin =
        origin === declared ||
        origin === declared?.replace("localhost", "127.0.0.1");
      if (safe || origin === undefined || declaredOrigin) {
        await route.fallback();
        return;
      }
      const { origin: _dropped, ...headers } = request.headers();
      const response = await route.fetch({ headers });
      await route.fulfill({
        response,
        headers: {
          ...response.headers(),
          "access-control-allow-origin": origin,
        },
      });
    },
  );
}
