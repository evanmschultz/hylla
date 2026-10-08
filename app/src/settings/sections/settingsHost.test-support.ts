import { DEFAULT_THEME_ID } from "@/modules/theme/types";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import shippedNotices from "../../../../crates/hylla-settings/seed/notices.json";

/** One native call, as the host received it. */
export type Call = { cmd: string; args: Record<string, unknown> };

/** One command's answer: what the native side returns, or throws. */
export type Answer = (args: Record<string, unknown>) => unknown;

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
 * The native side of a Settings window, at Tauri's own IPC boundary, so every
 * Hylla module a section reaches runs for real: the desktop's app-store rows
 * (`hylla_app_store_*`), the phone's store-plugin files, Tauri's event
 * plugin, autostart off, no shells found and the shipped notices. A list
 * reads empty and any other command answers nothing, as a host with nothing
 * declared does.
 * `answers` replaces any of these for one test.
 */
export function settingsHost(
  answers: Record<string, Answer> = {},
  disk: Disk = { desktop: {}, files: {} },
  window = "settings",
): { calls: Call[]; disk: Disk } {
  const calls: Call[] = [];
  mockWindows(window);
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      calls.push({ cmd, args });
      const answer = answers[cmd];
      if (answer !== undefined) return answer(args);
      const key = args.key as string;
      switch (cmd) {
        case "hylla_app_store_entries":
          return Object.entries(disk.desktop);
        case "hylla_app_store_set":
          disk.desktop[key] = args.value;
          return null;
        case "hylla_notices_get":
          return { notices: null, shipped: shippedNotices };
        case "plugin:autostart|is_enabled":
          return false;
        // A host with no shells or distros found still answers a list.
        case "pty_list_shells":
        case "wsl_list_distros":
          return [];
        case "plugin:store|load": {
          const path = args.path as string;
          for (const [rid, open] of openStores) if (open === path) return rid;
          const rid = openStores.size + 1;
          openStores.set(rid, path);
          return rid;
        }
      }
      if (cmd.startsWith("plugin:store|")) {
        const path = openStores.get(args.rid as number);
        if (path === undefined) throw `no store is open as ${args.rid}`;
        // This host's file, as the page sees it now.
        disk.files[path] ??= {};
        const held = disk.files[path];
        switch (cmd) {
          case "plugin:store|get":
            return [held[key], key in held];
          case "plugin:store|has":
            return key in held;
          case "plugin:store|entries":
            return Object.entries(held);
          case "plugin:store|set":
            held[key] = args.value;
            return null;
          case "plugin:store|delete": {
            const had = key in held;
            delete held[key];
            return had;
          }
          case "plugin:store|save":
            return null;
          default:
            throw `the test's store plugin has no ${cmd}`;
        }
      }
      if (cmd.endsWith("_list")) return [];
      return null;
    },
    { shouldMockEvents: true },
  );
  return { calls, disk };
}
