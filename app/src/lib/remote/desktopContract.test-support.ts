/**
 * One fixed run of calls through the phone's real link client, and the answers
 * a desktop owes it. `FakeDesktop` is held to them in `desktopContract.test.ts`
 * and the real desktop's `/rpc` in `desktopContract.desktop-link.test.ts`, so
 * the fake can only answer what the desktop answers to these calls: the event
 * listener bookkeeping, listing and attaching a desktop terminal, the phone's
 * own terminal from open through resize, write, reattach and close, a terminal
 * that is gone, the launch directory, push registration, and an undeclared
 * command. A value the desktop chooses (an id, a pid, a connection number, how
 * many bytes a shell printed) is held to its type, never its value.
 */

import { Channel } from "@tauri-apps/api/core";
import { openNativeLink } from "./nativeLink";
import { createRpcClient, type RpcClient } from "./rpcClient";

/** A terminal id neither desktop has. */
export const GONE_PTY = 4242;

/** A listener id this connection never received. */
const NO_LISTENER = 987_654;

/** An APNs device token in the shape Apple hands the phone. */
const PUSH_TOKEN =
  "A1B2C3D4E5F60718293A4B5C6D7E8F90A1B2C3D4E5F60718293A4B5C6D7E8F90";

/** The phone's own terminal: the size it opens at, and the size it moves to. */
const OPENED = { cols: 80, rows: 24 };
const RESIZED = { cols: 100, rows: 30 };

export type Outcome = { ok: unknown } | { err: string };

async function outcome(call: Promise<unknown>): Promise<Outcome> {
  try {
    return { ok: await call };
  } catch (e) {
    return { err: typeof e === "string" ? e : String(e) };
  }
}

/** `value` with each of `keys` replaced by whether it holds an integer. */
function typed(value: object, keys: string[]): Record<string, unknown> {
  const shaped: Record<string, unknown> = { ...value };
  for (const key of keys) shaped[key] = Number.isInteger(shaped[key]);
  return shaped;
}

/** `o`'s answer, {@link typed} by `keys`. */
function integers(o: Outcome, keys: string[]): Outcome {
  if (!("ok" in o) || o.ok === null || typeof o.ok !== "object") return o;
  return { ok: typed(o.ok, keys) };
}

/** The phone's rpc client over its native link to `/rpc`, once the link is up. */
export async function openRpc(): Promise<RpcClient> {
  const socket = openNativeLink("/rpc");
  // Before the link opens, so no frame the desktop sends first is missed.
  const rpc = createRpcClient(socket);
  await new Promise<void>((resolve, reject) => {
    socket.addEventListener("open", () => resolve());
    socket.addEventListener("close", (ev) =>
      reject(
        new Error(`the link closed before it opened: ${ev.code} ${ev.reason}`),
      ),
    );
  });
  return rpc;
}

export async function runContract(
  rpc: RpcClient,
): Promise<Record<string, Outcome>> {
  const listened = await outcome(
    rpc.invoke("plugin:event|listen", {
      event: "hylla:contract",
      target: { kind: "Any" },
      handler: 1,
    }),
  );
  const id = "ok" in listened ? Number(listened.ok) : Number.NaN;
  // The id is the desktop's to choose; only where it appears is the contract.
  const named = (o: Outcome): Outcome =>
    "err" in o
      ? { err: o.err.split(`event id ${id} `).join("event id <listener> ") }
      : o;
  const unlisten = (event: string, eventId: number) =>
    outcome(rpc.invoke("plugin:event|unlisten", { event, eventId }));

  const contract: Record<string, Outcome> = {
    listen: "ok" in listened ? { ok: Number.isInteger(listened.ok) } : listened,
    unlistenUnknown: await unlisten("hylla:contract", NO_LISTENER),
    unlistenOtherEvent: named(await unlisten("hylla:other", id)),
    unlisten: await unlisten("hylla:contract", id),
    unlistenAgain: named(await unlisten("hylla:contract", id)),
  };

  const sessions = await outcome(rpc.invoke("remote_sessions"));
  const listed =
    "ok" in sessions && Array.isArray(sessions.ok)
      ? (sessions.ok as { id: number }[])
      : [];
  contract.sessions =
    "ok" in sessions
      ? { ok: listed.map((s) => typed(s, ["id", "shell_pid"])) }
      : sessions;
  contract.attach = integers(
    await outcome(
      rpc.invoke("remote_pty_attach", {
        id: listed[0]?.id ?? GONE_PTY,
        device: "contract phone",
        onData: new Channel(),
      }),
    ),
    ["connection"],
  );

  const opened = await outcome(
    rpc.invoke("pty_open", {
      ...OPENED,
      cwd: null,
      workspace: null,
      blocks: false,
      shell: "/bin/sh",
      replayRingBytes: 65_536,
      onData: new Channel(),
      onExit: new Channel(),
    }),
  );
  contract.open = "ok" in opened ? { ok: Number.isInteger(opened.ok) } : opened;
  const own = "ok" in opened ? Number(opened.ok) : GONE_PTY;
  contract.resize = await outcome(
    rpc.invoke("pty_resize", { id: own, ...RESIZED }),
  );
  contract.write = await outcome(
    rpc.invoke("pty_write", new Uint8Array([0x61]), {
      headers: { "x-pty-id": String(own) },
    }),
  );
  contract.reattach = integers(
    await outcome(
      rpc.invoke("remote_pty_reattach", {
        id: own,
        onData: new Channel(),
        onExit: new Channel(),
      }),
    ),
    ["replayBytes"],
  );
  contract.close = await outcome(rpc.invoke("pty_close", { id: own }));

  contract.writeGone = await outcome(
    rpc.invoke("pty_write", new Uint8Array([0x61]), {
      headers: { "x-pty-id": String(GONE_PTY) },
    }),
  );
  contract.reattachGone = await outcome(
    rpc.invoke("remote_pty_reattach", {
      id: GONE_PTY,
      onData: new Channel(),
      onExit: new Channel(),
    }),
  );
  contract.closeGone = await outcome(rpc.invoke("pty_close", { id: GONE_PTY }));
  contract.launchDir = await outcome(rpc.invoke("get_launch_dir"));
  contract.pushRegister = await outcome(
    rpc.invoke("phone_push_register", {
      token: PUSH_TOKEN,
      environment: "sandbox",
      topic: "io.hylla.mobile.dev",
    }),
  );
  contract.undeclared = await outcome(rpc.invoke("secrets_get", {}));
  return contract;
}

/** What every desktop owes {@link runContract}, word for word. */
export const CONTRACT: Record<string, Outcome> = {
  listen: { ok: true },
  unlistenUnknown: {
    err: `event id ${NO_LISTENER} is not a listener this connection holds`,
  },
  unlistenOtherEvent: {
    err: 'event id <listener> listens to "hylla:contract", not "hylla:other"',
  },
  unlisten: { ok: null },
  unlistenAgain: {
    err: "event id <listener> is not a listener this connection holds",
  },
  sessions: { ok: [{ id: true, cols: 80, rows: 24, shell_pid: true }] },
  attach: {
    ok: { cols: 80, rows: 24, typingWaitLimitMs: 10_000, connection: true },
  },
  open: { ok: true },
  resize: { ok: null },
  write: { ok: null },
  reattach: {
    ok: {
      ...RESIZED,
      replayed: "full",
      replayBytes: true,
      exited: null,
      lost: null,
    },
  },
  close: { ok: null },
  writeGone: {
    err: `pty-gone: pty_write: terminal ${GONE_PTY} is gone; the desktop no longer has it`,
  },
  reattachGone: {
    err: `pty-gone: remote_pty_reattach: terminal ${GONE_PTY} is gone; the desktop no longer has it`,
  },
  closeGone: { ok: null },
  launchDir: { ok: "/work" },
  pushRegister: { ok: null },
  undeclared: {
    err: '"secrets_get" is not declared in Settings > Pairing > What the phone may start',
  },
};
