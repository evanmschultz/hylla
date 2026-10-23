import { currentWorkspaceEnv } from "@/modules/workspace";
import { Channel, invoke } from "@tauri-apps/api/core";

const textEncoder = new TextEncoder();

export type PtyHandlers = {
  onData: (bytes: Uint8Array) => void;
  onExit?: (code: number) => void;
};

export type PtySession = {
  id: number;
  write: (data: string) => Promise<void>;
  resize: (cols: number, rows: number) => Promise<void>;
  close: () => Promise<void>;
  /**
   * Stops hearing the shell without ending it, for a pane about to bind the
   * same shell afresh: `close` would end the shell it is taking back.
   */
  release?: () => void;
};

/** How much of a live shell's past came back with it after a reload. */
export type Replayed = "full" | "truncated" | "none";

export type Reattached = {
  session: PtySession;
  /** The size the replay was recorded at. */
  cols: number;
  rows: number;
  replayed: Replayed;
  /** Nonzero: `onData`'s first message is the replay, this long. */
  replayBytes: number;
  /**
   * The exit code of a shell that ended while no window held it, such as
   * while Hylla was closed. Its screen still comes back; no exit is sent.
   */
  exited: number | null;
  /**
   * Plain words for a shell lost without an exit, such as when the terminal
   * service stopped. Shown in place of an exit code.
   */
  lost: string | null;
  /**
   * The size each part of the replay was drawn at, `at` counted in its
   * bytes. A part read at another width loses the rows its shell wrapped.
   * Absent or empty: the replay is read at `cols` x `rows`.
   */
  sizes?: SizeAt[];
};

/** The terminal's size from byte `at` of some output on. */
export type SizeAt = { at: number; cols: number; rows: number };

/** What `pty_reattach` answers. */
export type ReattachReply = Omit<Reattached, "session">;

function channels(handlers: PtyHandlers) {
  // Raw bytes — no base64/JSON round-trip; messages arrive as ArrayBuffer.
  const onData = new Channel<ArrayBuffer>();
  const onExit = new Channel<number>();

  let released = false;
  const noop = () => {};
  const release = () => {
    if (released) return;
    released = true;
    onData.onmessage = noop;
    onExit.onmessage = noop;
  };

  onData.onmessage = (buf) => handlers.onData(new Uint8Array(buf));
  onExit.onmessage = (code) => {
    handlers.onExit?.(code);
    release();
  };
  return { onData, onExit, release };
}

function session(id: number, release: () => void): PtySession {
  let closed = false;
  const headers = { "x-pty-id": String(id) };
  return {
    id,
    // Raw bytes + id header: no JSON round-trip on the per-keystroke path.
    write: (data) => invoke("pty_write", textEncoder.encode(data), { headers }),
    resize: (c, r) => invoke("pty_resize", { id, cols: c, rows: r }),
    close: async () => {
      if (closed) return;
      closed = true;
      try {
        await invoke("pty_close", { id });
      } finally {
        release();
      }
    },
    release: () => {
      closed = true;
      release();
    },
  };
}

export async function openPty(
  cols: number,
  rows: number,
  handlers: PtyHandlers,
  cwd: string | undefined,
  blocks: boolean | undefined,
  shell: string | undefined,
  replayRingBytes: number,
  /** The kept tab's terminal this shell takes the place of, if any. */
  replaces?: number,
): Promise<PtySession> {
  const { onData, onExit, release } = channels(handlers);
  const id = await invoke<number>("pty_open", {
    cols,
    rows,
    cwd: cwd ?? null,
    workspace: currentWorkspaceEnv(),
    blocks: blocks ?? false,
    shell: shell ?? null,
    replayRingBytes,
    onData,
    onExit,
    ...(replaces !== undefined && { replaces }),
  });
  return session(id, release);
}

/**
 * Takes over a shell the previous page left running. Its replay arrives
 * through `onData` before any live output.
 */
export function reattachPty(
  id: number,
  handlers: PtyHandlers,
): Promise<Reattached> {
  return bind(id, handlers, (onData, onExit) =>
    invoke<ReattachReply>("pty_reattach", { id, onData, onExit }),
  );
}

async function bind(
  id: number,
  handlers: PtyHandlers,
  call: (
    onData: Channel<ArrayBuffer>,
    onExit: Channel<number>,
  ) => Promise<ReattachReply>,
): Promise<Reattached> {
  const { onData, onExit, release } = channels(handlers);
  try {
    const got = await call(onData, onExit);
    return { session: session(id, release), ...got };
  } catch (e) {
    release();
    throw e;
  }
}
