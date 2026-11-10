import type { Page } from "@playwright/test";

/**
 * The Tauri IPC a settings window runs on, for a settings page opened in a
 * plain browser tab: `window.__TAURI_INTERNALS__` with an `invoke` that answers
 * only the commands a spec names.
 *
 * A COMMAND NO SPEC NAMES FAILS LOUDLY, BY NAME. It logs
 * `e2e IPC mock: unmocked command <cmd>` as a console error, which fails the
 * test under `strict-page`, and rejects with `unmocked command <cmd>`. A silent
 * default would hand a new settings row a value no real desktop sends, and its
 * failure would name nothing. So a `null` a page relies on is written down as
 * an entry, never left to a default.
 *
 * WHAT A SPEC USING THIS MAY CLAIM: what a `get` entry or a handler bridges
 * comes from the live devserver; a `value` entry is a fixed answer and proves
 * nothing about a backend (HYLLA.md §9). The Tauri commands themselves are
 * proven in `src-tauri`'s own suites.
 */

/**
 * One command's answer, as data the page can receive.
 *
 * - `value`: this answer, a fresh copy per call.
 * - `reject`: rejects with a copy of this value, as a command's `Err` crosses
 *   the IPC boundary.
 * - `get`: the devserver's `GET <path>`, the body whole or its `field`. A
 *   failed status rejects with the string `<status> <body>`, the way a
 *   command's `Err(String)` crosses.
 */
export type IpcAnswer =
  | { readonly value: unknown }
  | { readonly reject: unknown }
  | { readonly get: string; readonly field?: string };

/** A command answered by code a spec runs in the page; see {@link IpcPage}. */
export type IpcHandler = (
  payload: Record<string, unknown> | undefined,
) => unknown;

/**
 * The page side, for a spec whose answer needs code: a second
 * `page.addInitScript`, added after {@link installSettingsIpc}, calls
 * `(window as unknown as IpcPage).__e2eIpc.handle({ <cmd>: handler })`. Init
 * scripts run in the order added. A command handled twice, or both handled and
 * answered, throws in the page, so one command has one answer.
 */
export interface IpcPage {
  __e2eIpc: { handle(handlers: Record<string, IpcHandler>): void };
}

/**
 * What every settings window sends as it opens, whatever its tab: it shows
 * itself, listens for and sends its own events, zooms, and loads its themes
 * and saved settings. Each answer is `null`; null suffices: no spec here
 * judges these calls. `hylla_shipped_differences` is `null`
 * too, which the notice above every tab draws as nothing to show.
 */
export const SETTINGS_WINDOW: Readonly<Record<string, IpcAnswer>> = {
  "plugin:window|show": { value: null },
  "plugin:event|listen": { value: null },
  "plugin:event|unlisten": { value: null },
  "plugin:event|emit": { value: null },
  "plugin:webview|set_webview_zoom": { value: null },
  theme_authority_snapshot: { value: null },
  hylla_app_store_entries: { value: null },
  hylla_app_store_get: { value: null },
  hylla_app_store_set: { value: null },
  hylla_app_store_delete: { value: null },
  hylla_shipped_differences: { value: null },
};

/** Reads a settings row makes, bridged to the devserver route that serves it. */
export const DEVSERVER_READS = {
  hylla_attachment_limits_get: { get: "/attachment_limits", field: "limits" },
  hylla_board_delivery_settings_get: {
    get: "/board_delivery_settings",
    field: "settings",
  },
  hylla_board_search_settings_get: {
    get: "/board_search_settings",
    field: "settings",
  },
  hylla_board_columns: { get: "/board_columns" },
  hylla_kanban_board: { get: "/kanban_board" },
  hylla_model_settings_list: { get: "/model_settings" },
  hylla_provider_settings_list: { get: "/provider_settings" },
} as const satisfies Record<string, IpcAnswer>;

/** The named entries of {@link DEVSERVER_READS}, so a spec takes only those it needs. */
export function reads(
  ...commands: (keyof typeof DEVSERVER_READS)[]
): Record<string, IpcAnswer> {
  return Object.fromEntries(commands.map((c) => [c, DEVSERVER_READS[c]]));
}

export interface SettingsIpcOptions {
  /**
   * The devserver's origin, `http://<host>:<port>`, that `get` entries read.
   * Required when any entry is a `get`.
   */
  readonly origin?: string;
  /** Every command the page may send that no handler answers. */
  readonly answers: Readonly<Record<string, IpcAnswer>>;
  /** What `@tauri-apps/plugin-os` reads, for a page that shows the platform. */
  readonly os?: Readonly<Record<string, string>>;
}

/** Installs the settings window's IPC before any page script runs. */
export async function installSettingsIpc(
  page: Page,
  { origin, answers, os }: SettingsIpcOptions,
): Promise<void> {
  const bridged = Object.keys(answers).filter((cmd) => "get" in answers[cmd]);
  if (origin === undefined && bridged.length > 0) {
    throw new Error(
      `installSettingsIpc: ${bridged.join(", ")} read the devserver, and no origin was given`,
    );
  }
  await page.addInitScript(
    ({ origin, answers, os }) => {
      type Answer =
        | { value: unknown }
        | { reject: unknown }
        | { get: string; field?: string };
      type Handler = (payload: Record<string, unknown> | undefined) => unknown;
      const w = window as unknown as {
        __TAURI_INTERNALS__?: Record<string, unknown>;
        __TAURI_EVENT_PLUGIN_INTERNALS__?: Record<string, unknown>;
        __TAURI_OS_PLUGIN_INTERNALS__?: Record<string, string>;
        __e2eIpc?: { handle(handlers: Record<string, Handler>): void };
      };
      w.__TAURI_INTERNALS__ = w.__TAURI_INTERNALS__ ?? {};
      w.__TAURI_EVENT_PLUGIN_INTERNALS__ =
        w.__TAURI_EVENT_PLUGIN_INTERNALS__ ?? {};
      if (os !== null) w.__TAURI_OS_PLUGIN_INTERNALS__ = os;
      w.__TAURI_INTERNALS__.metadata = {
        currentWindow: { label: "settings" },
        currentWebview: { windowLabel: "settings", label: "settings" },
      };

      const handlers = new Map<string, Handler>();
      w.__e2eIpc = {
        handle(table) {
          for (const [cmd, handler] of Object.entries(table)) {
            if (handlers.has(cmd) || Object.hasOwn(answers, cmd))
              throw new Error(`e2e IPC mock: ${cmd} is answered twice`);
            handlers.set(cmd, handler);
          }
        },
      };

      const answered = async (answer: Answer) => {
        if ("value" in answer) return structuredClone(answer.value);
        if ("reject" in answer) throw structuredClone(answer.reject);
        const res = await fetch(`${origin}${answer.get}`);
        if (!res.ok) throw `${res.status} ${await res.text()}`;
        const body = await res.json();
        return answer.field === undefined ? body : body[answer.field];
      };

      const callbacks = new Map<number, (data: unknown) => unknown>();
      w.__TAURI_INTERNALS__.invoke = async (
        cmd: string,
        payload?: Record<string, unknown>,
      ) => {
        const handler = handlers.get(cmd);
        if (handler !== undefined) return handler(payload);
        if (Object.hasOwn(answers, cmd))
          return answered(answers[cmd] as Answer);
        // Logged as well as rejected: a page that catches the rejection
        // still fails the test, naming the command.
        console.error(`e2e IPC mock: unmocked command ${cmd}`);
        throw `unmocked command ${cmd}`;
      };
      w.__TAURI_INTERNALS__.transformCallback = (
        cb?: (data: unknown) => unknown,
        once = false,
      ) => {
        const id = Math.floor(Math.random() * 2 ** 31);
        callbacks.set(id, (data: unknown) => {
          if (once) callbacks.delete(id);
          return cb?.(data);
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
    { origin: origin ?? "", answers, os: os ?? null },
  );
}
