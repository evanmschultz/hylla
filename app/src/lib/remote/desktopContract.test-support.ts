/**
 * One fixed run of calls through the phone's real link client, and the answers
 * a desktop owes it. `FakeDesktop` is held to them in `desktopContract.test.ts`
 * and the real desktop's `/rpc` in `desktopContract.desktop-link.test.ts`, so
 * the fake can only answer what the desktop answers.
 */

import { Channel } from "@tauri-apps/api/core";
import { openNativeLink } from "./nativeLink";
import { createRpcClient, type RpcClient } from "./rpcClient";

/** A terminal id neither desktop has. */
export const GONE_PTY = 4242;

/** A listener id this connection never received. */
const NO_LISTENER = 987_654;

export type Outcome = { ok: unknown } | { err: string };

async function outcome(call: Promise<unknown>): Promise<Outcome> {
  try {
    return { ok: await call };
  } catch (e) {
    return { err: typeof e === "string" ? e : String(e) };
  }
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

  return {
    listen: "ok" in listened ? { ok: Number.isInteger(listened.ok) } : listened,
    unlistenUnknown: await unlisten("hylla:contract", NO_LISTENER),
    unlistenOtherEvent: named(await unlisten("hylla:other", id)),
    unlisten: await unlisten("hylla:contract", id),
    unlistenAgain: named(await unlisten("hylla:contract", id)),
    sessions: await outcome(rpc.invoke("remote_sessions")),
    writeGone: await outcome(
      rpc.invoke("pty_write", new Uint8Array([0x61]), {
        headers: { "x-pty-id": String(GONE_PTY) },
      }),
    ),
    reattachGone: await outcome(
      rpc.invoke("remote_pty_reattach", {
        id: GONE_PTY,
        onData: new Channel(),
        onExit: new Channel(),
      }),
    ),
    closeGone: await outcome(rpc.invoke("pty_close", { id: GONE_PTY })),
    undeclared: await outcome(rpc.invoke("secrets_get", {})),
  };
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
  sessions: { ok: [] },
  writeGone: {
    err: `pty-gone: pty_write: terminal ${GONE_PTY} is gone; the desktop no longer has it`,
  },
  reattachGone: {
    err: `pty-gone: remote_pty_reattach: terminal ${GONE_PTY} is gone; the desktop no longer has it`,
  },
  closeGone: { ok: null },
  undeclared: {
    err: '"secrets_get" is not declared in Settings > Pairing > What the phone may start',
  },
};
