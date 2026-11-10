import {
  ConnectionError,
  type RemoteConnection,
} from "@/lib/remote/connection";
import type { CloseInfo } from "@/lib/remote/frames";
import { isPtyGone } from "@/lib/remote/ptyGone";
import { invoke } from "@tauri-apps/api/core";
import type { PtySession, SizeAt } from "./pty-bridge";

/**
 * A desktop terminal session this leaf mirrors. The desktop owns its lifetime;
 * its size is the screen of whichever device has control.
 */
export type RemoteTarget = {
  connection: RemoteConnection;
  sessionId: number;
  /**
   * The desktop shell behind `sessionId` when attached. A saved tab can
   * outlive its shell, and another data directory can hand out the same id,
   * so this tells this tab's shell from whatever now holds the id.
   */
  shellPid?: number;
};

export type RemoteHandlers = {
  onData: (bytes: Uint8Array) => void;
  onSize: (cols: number, rows: number) => void;
  onReplayBegin: (truncated: boolean) => void;
  /** Sizes the replay's parts were drawn at, `at` counted in its bytes. */
  onReplaySizes: (sizes: SizeAt[]) => void;
  /** Every byte of the replay has been handed to `onData`. */
  onReplayEnd: () => void;
  /** `info` is null when the phone ended the attach itself and no close frame exists. */
  onClose: (info: CloseInfo | null, error: ConnectionError | null) => void;
};

/** Why a keystroke into an attach that has ended reached nobody. */
export const NOT_SENT =
  "This terminal is no longer connected to your computer. Typing was not sent.";

/**
 * A keystroke refused because the attach has ended. Its own type, so the pane
 * says these words as they are, with no error name in front of them.
 */
export class TypingNotSent extends ConnectionError {
  constructor() {
    super("state", NOT_SENT);
  }
}

/**
 * Attaches the connection to `sessionId` and exposes it as a PtySession.
 * The connection is single-attach, so the returned session owns it: close()
 * ends the socket, which the server treats as a detach, never a kill.
 */
export function attachRemote(
  target: RemoteTarget,
  handlers: RemoteHandlers,
): PtySession {
  const { connection, sessionId } = target;
  let lastError: ConnectionError | null = null;
  let closed = false;

  const offs: (() => void)[] = [];
  const detach = () => {
    for (const off of offs) off();
    offs.length = 0;
  };

  offs.push(
    connection.on("frame", (frame) => {
      switch (frame.kind) {
        case "output":
          handlers.onData(frame.data);
          return;
        case "size":
          handlers.onSize(frame.cols, frame.rows);
          return;
        case "replay-begin":
          handlers.onReplayBegin(frame.truncated);
          return;
        case "replay-sizes":
          handlers.onReplaySizes(frame.sizes);
          return;
        case "replay-end":
          handlers.onReplayEnd();
          return;
        case "sessions":
          lastError = new ConnectionError(
            "protocol",
            "server sent SESSIONS after ATTACH",
          );
          connection.close();
          return;
      }
    }),
    connection.on("error", (e) => {
      lastError = e;
      // The computer no longer has the terminal: nothing more comes or goes,
      // so the attach ends now rather than waiting on a close.
      if (isPtyGone(e.message)) {
        closed = true;
        detach();
        connection.close();
        handlers.onClose(null, e);
      }
    }),
    connection.on("close", (info) => {
      detach();
      handlers.onClose(info, lastError);
    }),
  );

  try {
    connection.attach(sessionId);
  } catch (e) {
    detach();
    throw e;
  }

  return {
    id: sessionId,
    write: async (data) => {
      if (data.length === 0) return;
      // The socket closes before its close event lands, and an ended attach
      // takes nothing: either way the keystroke reached nobody, so the caller
      // is told and says so in the pane rather than it looking typed.
      if (closed || connection.state === "closed") {
        throw new TypingNotSent();
      }
      try {
        connection.sendInput(data);
      } catch (e) {
        // Callers fire and forget, so a rejection here would go unhandled and
        // the pane would keep accepting keystrokes that reach nobody.
        closed = true;
        detach();
        connection.close();
        handlers.onClose(
          null,
          e instanceof ConnectionError
            ? e
            : new ConnectionError("transport", String(e)),
        );
      }
    },
    // The phone's screen, not its grid: the desktop keeps it and resizes the
    // terminal to it only when this phone takes control.
    resize: async (cols, rows) => {
      if (closed || connection.state === "closed") return;
      await invoke("pty_resize", { id: sessionId, cols, rows });
    },
    close: async () => {
      if (closed) return;
      closed = true;
      detach();
      connection.close();
    },
  };
}
