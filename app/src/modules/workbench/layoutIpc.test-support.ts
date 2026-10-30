import {
  createHyllaClient,
  type HyllaClient,
  type WorkbenchLayout,
} from "@/lib/hylla";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";

/**
 * The desktop's `hylla_ui_layout_*` commands at the Tauri IPC boundary, the
 * one place Tauri documents a front-end stand-in: the real Hylla client calls
 * them, and the row lives here between launches as settings.db keeps it. The
 * real row is proven against the devserver in
 * `tests/e2e/hylla-views.spec.ts` ("the layout row in settings.db").
 *
 * A command it does not know rejects, so a call this file never answers is
 * never answered silently.
 */
export interface LayoutRowIpc {
  /** A real {@link HyllaClient} on the Tauri leg. */
  readonly client: HyllaClient;
  /** The row as saved, null when none is. */
  row: WorkbenchLayout | null;
  /** How many times the row was read. */
  gets: number;
  /** Every row written, in order. */
  readonly sets: WorkbenchLayout[];
  /** When set, a read rejects with this message, as the backend's error. */
  failGet: string | null;
  /** When set, a write rejects with this message and saves nothing. */
  failSet: string | null;
  /** A write waits here before the boundary accepts or rejects it. */
  waitSet: Promise<void> | null;
}

export function layoutRowIpc(
  start: WorkbenchLayout | null = null,
): LayoutRowIpc {
  const ipc: LayoutRowIpc = {
    client: createHyllaClient({ transport: { kind: "tauri" } }),
    row: start === null ? null : structuredClone(start),
    gets: 0,
    sets: [],
    failGet: null,
    failSet: null,
    waitSet: null,
  };
  mockIPC(async (cmd, args) => {
    switch (cmd) {
      case "hylla_ui_layout_get":
        ipc.gets += 1;
        if (ipc.failGet !== null) throw ipc.failGet;
        return ipc.row === null ? null : structuredClone(ipc.row);
      case "hylla_ui_layout_set": {
        if (ipc.waitSet !== null) await ipc.waitSet;
        if (ipc.failSet !== null) throw ipc.failSet;
        const { layout } = args as { layout: WorkbenchLayout };
        ipc.sets.push(structuredClone(layout));
        ipc.row = structuredClone(layout);
        return null;
      }
      default:
        throw `no stand-in for ${cmd}`;
    }
  });
  return ipc;
}

export function deferredLayoutWrite(): {
  promise: Promise<void>;
  resolve: () => void;
} {
  let resolve!: () => void;
  const promise = new Promise<void>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

/** Removes the IPC stand-in; call after each test. */
export function clearLayoutRowIpc(): void {
  clearMocks();
}
