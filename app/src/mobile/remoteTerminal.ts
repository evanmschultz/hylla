import type {
  ConnectionError,
  RemoteConnection,
} from "@/lib/remote/connection";
import type { CloseInfo } from "@/lib/remote/frames";
import { attachRemote } from "@/modules/terminal/lib/remote-bridge";
import { buildTerminalTheme } from "@/styles/terminalTheme";
import { Terminal } from "@xterm/xterm";
import { type BarKey, barKeyBytes, ctrlChord } from "./keys";

export type EndReport = {
  info: CloseInfo | null;
  error: ConnectionError | null;
};

export type RemoteTerminalState = { ctrl: boolean; end: EndReport | null };

export interface RemoteTerminal {
  readonly sessionId: number;
  readonly term: Terminal;
  snapshot(): RemoteTerminalState;
  subscribe(fn: () => void): () => void;
  /** Opens xterm into `node` once; later calls are no-ops so a remount keeps the grid. */
  mount(node: HTMLElement): void;
  toggleCtrl(): void;
  pressKey(key: BarKey): void;
  /** Detach: the desktop session keeps running. */
  close(): void;
}

const QUEUE_MARK = new Uint8Array(0);

/**
 * Attaches at call time, not in an effect: the connection is single-attach and
 * a StrictMode remount would otherwise attach twice. xterm lives here too, so a
 * remount rebinds the same grid instead of losing output already written.
 */
export function openRemoteTerminal(
  connection: RemoteConnection,
  sessionId: number,
): RemoteTerminal {
  const term = new Terminal({
    cols: 80,
    rows: 24,
    theme: buildTerminalTheme(),
    fontFamily: "ui-monospace, Menlo, monospace",
    fontSize: 12,
  });
  let state: RemoteTerminalState = { ctrl: false, end: null };
  const listeners = new Set<() => void>();
  const set = (next: Partial<RemoteTerminalState>) => {
    state = { ...state, ...next };
    for (const fn of listeners) fn();
  };

  let pty: ReturnType<typeof attachRemote>;
  try {
    pty = attachRemote(
      { connection, sessionId },
      {
        onData: (bytes) => term.write(bytes),
        // The desktop owns the size; the phone mirrors it and never sends one.
        onSize: (cols, rows) => {
          if (cols > 0 && rows > 0) {
            term.write(QUEUE_MARK, () => term.resize(cols, rows));
          }
        },
        // Queued: a bare reset() runs before already-queued output is parsed.
        onReplayBegin: () => term.write(QUEUE_MARK, () => term.reset()),
        onClose: (info, error) => {
          term.options.disableStdin = true;
          if (info || error) set({ end: { info, error } });
        },
      },
    );
  } catch (e) {
    term.dispose();
    throw e;
  }

  // The one input path: typed keys and key-bar bytes both arrive here.
  term.onData((data) => {
    let out = data;
    if (state.ctrl) {
      out = ctrlChord(data) ?? data;
      set({ ctrl: false });
    }
    void pty.write(out);
  });

  let opened = false;
  return {
    sessionId,
    term,
    snapshot: () => state,
    subscribe(fn) {
      listeners.add(fn);
      return () => {
        listeners.delete(fn);
      };
    },
    mount(node) {
      if (opened) return;
      opened = true;
      term.open(node);
    },
    toggleCtrl() {
      set({ ctrl: !state.ctrl });
    },
    pressKey(key) {
      const bytes = barKeyBytes(
        key,
        term.modes.applicationCursorKeysMode,
        state.ctrl,
      );
      if (state.ctrl) set({ ctrl: false });
      term.input(bytes, true);
    },
    close() {
      void pty.close();
      term.dispose();
    },
  };
}
