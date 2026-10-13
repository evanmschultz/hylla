import { mockIPC } from "@tauri-apps/api/mocks";
import { vi } from "vitest";

export type Call = { cmd: string; args: Record<string, unknown> };

/** What each side has stored, kept across a fresh module load. */
export type Disk = {
  desktop: Record<string, unknown>;
  files: Record<string, Record<string, unknown>>;
};

/**
 * The real settings store over Tauri's IPC boundary, on both of its paths:
 * the desktop's settings.db commands and the phone's store-plugin files. Only
 * the native side is answered here; every Hylla module in between is real.
 * `disk` keeps what each side has stored across a fresh module load, which is
 * how a relaunch reads a setting back.
 */
export function answerIpc(disk: Disk): Call[] {
  const calls: Call[] = [];
  const paths = new Map<number, string>();
  const memory = new Map<number, Record<string, unknown>>();
  const answer = (cmd: string, raw: unknown): unknown => {
    const args = (raw ?? {}) as Record<string, unknown>;
    calls.push({ cmd, args });
    const key = args.key as string;
    switch (cmd) {
      case "hylla_app_store_entries":
        return Object.entries(disk.desktop);
      case "hylla_app_store_get":
        return disk.desktop[key] ?? null;
      case "hylla_app_store_set":
        disk.desktop[key] = args.value;
        return null;
      case "hylla_app_store_delete": {
        const had = key in disk.desktop;
        delete disk.desktop[key];
        return had;
      }
      case "plugin:store|load": {
        const rid = paths.size + 1;
        const path = args.path as string;
        paths.set(rid, path);
        memory.set(rid, structuredClone(disk.files[path] ?? {}));
        return rid;
      }
    }
    const rid = args.rid as number;
    const held = memory.get(rid);
    if (!held) throw new Error(`unanswered IPC command: ${cmd}`);
    switch (cmd) {
      case "plugin:store|entries":
        return Object.entries(held);
      case "plugin:store|get":
        return [held[key], key in held];
      case "plugin:store|has":
        return key in held;
      case "plugin:store|set":
        held[key] = args.value;
        return null;
      case "plugin:store|delete": {
        const had = key in held;
        delete held[key];
        return had;
      }
      case "plugin:store|clear":
        for (const k of Object.keys(held)) delete held[k];
        return null;
      case "plugin:store|save":
        disk.files[paths.get(rid) as string] = structuredClone(held);
        return null;
      default:
        throw new Error(`unanswered IPC command: ${cmd}`);
    }
  };
  // Tauri's own event mock carries what one window emits to every listener,
  // as the desktop's event bus does.
  mockIPC(answer, { shouldMockEvents: true });
  return calls;
}

/** Every key and value the store wrote, on either side. */
export function writes(calls: Call[]): unknown[][] {
  return calls
    .filter(
      (c) => c.cmd === "hylla_app_store_set" || c.cmd === "plugin:store|set",
    )
    .map((c) => [c.args.key, c.args.value]);
}

/** The store picks its path when its module loads, so each build loads fresh. */
export async function freshStore(build: "desktop" | "mobile") {
  vi.resetModules();
  if (build === "mobile") vi.stubEnv("MODE", "mobile");
  return import("./store");
}
