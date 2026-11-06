import {
  type Answer,
  type Call,
  NEVER_PAIRED,
  type PairingDesktop,
  pairingDesktop,
} from "@/features/pairing/desktop.test-support";
import { DEFAULT_THEME_ID } from "@/modules/theme/types";
import shippedNotices from "../../../../crates/hylla-settings/seed/notices.json";
import shippedNoticeReadSync from "../../../../crates/hylla-settings/seed/notice_read_sync.json";

export type { Answer, Call };

/**
 * The desktop's theme authority (`theme_authority_snapshot` and
 * `theme_authority_mutate`): one revisioned list of custom themes and the
 * theme selected, as the Rust side holds them. A write against a revision
 * that moved is retryable, as there; every other write commits. Deleting the
 * selected theme selects the shipped default, as there.
 */
export function themeAuthority(): {
  state: { revision: number; records: { id: string }[]; selected: string };
  answers: Record<string, Answer>;
} {
  const state = {
    revision: 1,
    records: [] as { id: string }[],
    selected: "terax-default",
  };
  const snapshot = () => ({
    schemaVersion: 1,
    revision: state.revision,
    replayReceiptCapacity: 256,
    ...(state.revision > 1
      ? { oldestReplayRevision: Math.max(2, state.revision - 255) }
      : {}),
    selectedThemeId: state.selected,
    records: structuredClone(state.records),
    usableRecords: structuredClone(state.records),
    conflicts: [],
    migrationDiagnostics: [],
  });
  return {
    state,
    answers: {
      theme_authority_snapshot: () => snapshot(),
      theme_authority_mutate: ({ request }) => {
        const r = request as {
          requestId: string;
          expectedRevision: number;
          operation:
            | { kind: "select"; themeId: string }
            | { kind: "upsert"; record: { id: string } }
            | { kind: "delete"; themeId: string };
        };
        if (r.expectedRevision !== state.revision) {
          return {
            status: "retryable",
            requestId: r.requestId,
            message: "the theme list moved",
          };
        }
        const op = r.operation;
        if (op.kind === "select") state.selected = op.themeId;
        else if (op.kind === "delete") {
          state.records = state.records.filter((t) => t.id !== op.themeId);
          if (state.selected === op.themeId) state.selected = DEFAULT_THEME_ID;
        } else
          state.records = [
            ...state.records.filter((t) => t.id !== op.record.id),
            op.record,
          ];
        state.revision += 1;
        return {
          status: "committed",
          requestId: r.requestId,
          revision: state.revision,
          snapshot: snapshot(),
          repairs: [],
          delivery: { status: "delivered" },
        };
      },
    },
  };
}

/** What each side has stored: the desktop's app-store rows, the phone's files. */
export type Disk = {
  desktop: Record<string, unknown>;
  files: Record<string, Record<string, unknown>>;
};

/**
 * The store-plugin files open on the native side, by resource id. A page
 * opens each store once and keeps its id for as long as it lives, across
 * every test in a file, so the ids outlive any one host.
 */
const openStores = new Map<number, string>();

/**
 * The phone's store-plugin commands over `disk.files`: each open file is read
 * and written where the page sees it, so a relaunch reads it back.
 */
function storePlugin(disk: Disk): Record<string, Answer> {
  /** The file open as `rid`, as this host holds it now. */
  const file = (rid: unknown): Record<string, unknown> => {
    const path = openStores.get(rid as number);
    if (path === undefined) throw `no store is open as ${rid}`;
    disk.files[path] ??= {};
    return disk.files[path];
  };
  return {
    "plugin:store|load": ({ path }) => {
      for (const [rid, open] of openStores) if (open === path) return rid;
      const rid = openStores.size + 1;
      openStores.set(rid, path as string);
      return rid;
    },
    "plugin:store|get": ({ rid, key }) => {
      const held = file(rid);
      return [held[key as string], (key as string) in held];
    },
    "plugin:store|has": ({ rid, key }) => (key as string) in file(rid),
    "plugin:store|entries": ({ rid }) => Object.entries(file(rid)),
    "plugin:store|set": ({ rid, key, value }) => {
      file(rid)[key as string] = value;
      return null;
    },
    "plugin:store|delete": ({ rid, key }) => {
      const held = file(rid);
      const had = (key as string) in held;
      delete held[key as string];
      return had;
    },
    "plugin:store|save": ({ rid }) => {
      file(rid);
      return null;
    },
  };
}

/**
 * What every Settings section reads from a desktop with nothing declared
 * yet: no model, provider, harness or prompt row, no shipped default
 * changed, no attachment limit or board-search row, no folder or file
 * trusted, the shipped notices with their seeded read-sync preference, and
 * themes, autostart off, no shell, font or language server found, and a
 * phone link that was never paired. Each answer is the command's real empty
 * shape.
 */
function nothingDeclared(): Record<string, Answer> {
  const empty = () => [];
  return {
    ...NEVER_PAIRED,
    ...themeAuthority().answers,
    hylla_notices_get: () => ({ notices: null, shipped: shippedNotices }),
    hylla_notice_read_sync_get: () => ({ preference: shippedNoticeReadSync }),
    "plugin:autostart|is_enabled": () => false,
    pty_list_shells: empty,
    wsl_list_distros: empty,
    hylla_model_settings_list: empty,
    hylla_concept_analogy_policy_get: () => null,
    hylla_provider_settings_list: empty,
    hylla_harness_list: empty,
    hylla_prompt_list: empty,
    hylla_shipped_differences: empty,
    hylla_trust_list: () => ({ items: [], truncated: false }),
    hylla_file_trust_list: empty,
    // No language server found on the PATH.
    lsp_detect: () => null,
    // Two terminals running, one ended: the sessions list is judged full.
    pty_sessions: () => [
      {
        id: 1,
        shellPid: 101,
        name: null,
        command: "zsh",
        folder: "/Users/me/hylla",
        startedMs: 0,
        outputMs: 0,
        ended: null,
        service: "/data/sessions.sock",
      },
      {
        id: 2,
        shellPid: 102,
        name: "HYLLA - MAIN",
        command: null,
        folder: null,
        startedMs: 0,
        outputMs: 0,
        ended: 0,
        service: "/data/sessions.sock",
      },
    ],
    "plugin:app|name": () => "Hylla",
    "plugin:app|version": () => "0.0.0",
    "plugin:app|identifier": () => "app.hylla.test",
    "plugin:os|arch": () => "aarch64",
    "plugin:os|platform": () => "macos",
    hylla_attachment_limits_get: () => null,
    hylla_board_search_settings_get: () => null,
    hylla_board_delivery_settings_get: () => ({
      skip_states: ["archived"],
      skip_columns: [],
    }),
    hylla_kanban_board: () => ({
      columns: [{ name: "backlog", label: "Backlog" }],
      cards: [],
    }),
    hylla_board_sessions_get: () => null,
    "plugin:webview|set_webview_zoom": () => null,
    // No font installed: the lookup refuses as `fonts.rs` does.
    installed_font_family: ({ name }) => {
      throw { kind: "not_installed", family: name };
    },
  };
}

/**
 * The native side of a Settings window, at Tauri's own IPC boundary, so every
 * Hylla module a section reaches runs for real: the desktop's app-store rows
 * (`hylla_app_store_*`), the phone's store-plugin files, Tauri's event
 * plugin, and every section's reads of a desktop with nothing declared.
 * `answers` replaces any of these for one test, read at each call. A command
 * nobody answers is refused by name, so a section that starts asking for
 * something new fails loud rather than reading an empty answer it never had.
 */
export function settingsHost(
  answers: Record<string, Answer> = {},
  disk: Disk = { desktop: {}, files: {} },
  window = "settings",
): { calls: Call[]; disk: Disk; desktop: PairingDesktop } {
  const desktop = pairingDesktop(answers, {
    window,
    fallback: {
      ...nothingDeclared(),
      hylla_app_store_entries: () => Object.entries(disk.desktop),
      hylla_app_store_get: ({ key }) => disk.desktop[key as string] ?? null,
      hylla_app_store_set: ({ key, value }) => {
        disk.desktop[key as string] = value;
        return null;
      },
      hylla_app_store_delete: ({ key }) => {
        const had = (key as string) in disk.desktop;
        delete disk.desktop[key as string];
        return had;
      },
      ...storePlugin(disk),
    },
  });
  return { calls: desktop.sent, disk, desktop };
}
