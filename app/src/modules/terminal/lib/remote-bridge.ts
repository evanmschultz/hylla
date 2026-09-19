import {
  ConnectionError,
  type RemoteConnection,
} from "@/lib/remote/connection";
import type { CloseInfo } from "@/lib/remote/frames";
import type { PtySession } from "./pty-bridge";

/**
 * Who may type into an attached desktop session. `open` is the state before
 * any refusal: the desktop grants the lease to the first view silently.
 */
export type TypingLeaseState =
  | { kind: "open" }
  | { kind: "held"; holder: string }
  | { kind: "lost"; holder: string }
  | { kind: "taking-over" }
  | { kind: "failed"; reason: string };

export interface TypingLease {
  current(): TypingLeaseState;
  subscribe(fn: (state: TypingLeaseState) => void): () => void;
  /** Resolves once the desktop has moved the lease; its failure lands in `current()`. */
  takeOver(): Promise<void>;
}

/** A desktop terminal session this leaf mirrors; the desktop owns its lifetime and size. */
export type RemoteTarget = {
  connection: RemoteConnection;
  sessionId: number;
  /** Absent where one connection is one typist and no lease exists. */
  lease?: TypingLease;
};

export type RemoteHandlers = {
  onData: (bytes: Uint8Array) => void;
  onSize: (cols: number, rows: number) => void;
  onReplayBegin: (truncated: boolean) => void;
  /** `info` is null when the phone ended the attach itself and no close frame exists. */
  onClose: (info: CloseInfo | null, error: ConnectionError | null) => void;
};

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
        case "replay-end":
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
      // The socket closes before its close event lands; keystrokes in that gap
      // have nowhere to go, and the close event reports the detach.
      if (closed || data.length === 0 || connection.state === "closed") return;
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
    resize: async () => {},
    close: async () => {
      if (closed) return;
      closed = true;
      detach();
      connection.close();
    },
  };
}
