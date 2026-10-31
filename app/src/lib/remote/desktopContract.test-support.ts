/**
 * One fixed run of calls through the phone's real link client, and the answers
 * a desktop owes it. `FakeDesktop` is held to them in `desktopContract.test.ts`
 * and the real desktop's `/rpc` in `desktopContract.desktop-link.test.ts`, so
 * the fake can only answer what the desktop answers to these calls: the event
 * listener bookkeeping, listing and attaching a desktop terminal, a terminal
 * the phone starts, which is the desktop's like any other, from open through
 * attach, resize, write and close, a terminal that is gone, the launch
 * directory, push registration, the person's drafts where none is kept and
 * one saved, overtaken and removed, and an undeclared command. A value the desktop
 * chooses (an id, a pid, a connection number) is held to its type, never its
 * value.
 */

import { dialDesktop } from "@/mobile/desktopLink";
import { Channel } from "@tauri-apps/api/core";
import type { RpcClient } from "./rpcClient";

/** A terminal id neither desktop has. */
export const GONE_PTY = 4242;

/** A listener id this connection never received. */
const NO_LISTENER = 987_654;

/** An APNs device token in the shape Apple hands the phone. */
const PUSH_TOKEN =
  "A1B2C3D4E5F60718293A4B5C6D7E8F90A1B2C3D4E5F60718293A4B5C6D7E8F90";

/** A terminal the phone starts: the size it opens at, and the size it moves to. */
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

/**
 * The phone's rpc client over its native link to `/rpc`, once the link is up,
 * dialled as the phone dials: bounded by the frame size the desktop declared,
 * and reading split answers.
 */
export function openRpc(): Promise<RpcClient> {
  return dialDesktop();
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
      device: "contract phone",
    }),
  );
  contract.open = integers(opened, ["id", "shellPid"]);
  const started =
    "ok" in opened && opened.ok !== null && typeof opened.ok === "object"
      ? Number((opened.ok as { id: unknown }).id)
      : GONE_PTY;
  // Typed into only once this link attaches it, as every terminal is. The
  // id is the desktop's to choose; only where it appears is the contract.
  const unattached = await outcome(
    rpc.invoke("pty_write", new Uint8Array([0x61]), {
      headers: { "x-pty-id": String(started) },
    }),
  );
  contract.writeUnattached =
    "err" in unattached
      ? {
          err: unattached.err
            .split(`terminal ${started} `)
            .join("terminal <started> "),
        }
      : unattached;
  contract.attachStarted = integers(
    await outcome(
      rpc.invoke("remote_pty_attach", {
        id: started,
        device: "contract phone",
        onData: new Channel(),
      }),
    ),
    ["connection"],
  );
  contract.resize = await outcome(
    rpc.invoke("pty_resize", { id: started, ...RESIZED }),
  );
  contract.write = await outcome(
    rpc.invoke("pty_write", new Uint8Array([0x61]), {
      headers: { "x-pty-id": String(started) },
    }),
  );
  contract.close = await outcome(rpc.invoke("pty_close", { id: started }));

  contract.writeGone = await outcome(
    rpc.invoke("pty_write", new Uint8Array([0x61]), {
      headers: { "x-pty-id": String(GONE_PTY) },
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
  // The person's drafts: none kept for a card, and removing none is no
  // refusal (DL-738).
  contract.draftNone = await outcome(
    rpc.invoke("hylla_draft_get", { request: { card_id: NO_CARD } }),
  );
  contract.draftClearNone = await outcome(
    rpc.invoke("hylla_draft_clear", {
      request: { card_id: NO_CARD, base: NO_VERSION },
    }),
  );
  // A draft for no one on a card both desktops have: saved, a second first
  // save is stale and carries the first one's text, a save over the version
  // read lands, and a removal over the older version is stale too.
  const save = (text: string, base?: string) =>
    outcome(
      rpc.invoke("hylla_draft_save", {
        request: {
          card_id: DRAFT_CARD,
          text,
          to: [],
          ...(base === undefined ? {} : { base }),
        },
      }),
    );
  const first = await save("Begun here");
  const firstVersion = versionOf(first);
  contract.draftSaved = drafted(first);
  contract.draftSecondFirst = drafted(await save("Begun elsewhere"));
  const further = await save("Written further", firstVersion);
  contract.draftFurther = drafted(further);
  contract.draftClearOlder = drafted(
    await outcome(
      rpc.invoke("hylla_draft_clear", {
        request: { card_id: DRAFT_CARD, base: firstVersion ?? NO_VERSION },
      }),
    ),
  );
  contract.draftClear = await outcome(
    rpc.invoke("hylla_draft_clear", {
      request: {
        card_id: DRAFT_CARD,
        base: versionOf(further) ?? NO_VERSION,
      },
    }),
  );
  contract.draftGone = await outcome(
    rpc.invoke("hylla_draft_get", { request: { card_id: DRAFT_CARD } }),
  );
  contract.undeclared = await outcome(rpc.invoke("secrets_get", {}));
  return contract;
}

/** A card neither desktop has, and a draft version none of them made. */
const NO_CARD = "hylla.work@main/card/contract-no-such-card";
const NO_VERSION = "00000000-0000-4000-8000-000000000000";

/** A card both desktops have, in a column the board shows. */
export const DRAFT_CARD = "hylla.work@main/card/contract-draft";

type Answered = {
  draft?: Record<string, unknown>;
  current?: Record<string, unknown>;
};

/** The version a draft answer carries, saved or current. */
function versionOf(o: Outcome): string | undefined {
  if (!("ok" in o) || o.ok === null || typeof o.ok !== "object")
    return undefined;
  const a = o.ok as Answered;
  const v = (a.draft ?? a.current)?.version;
  return typeof v === "string" ? v : undefined;
}

/**
 * `o` with the draft's version and time held to their type: each desktop
 * chooses its own.
 */
function drafted(o: Outcome): Outcome {
  if (!("ok" in o) || o.ok === null || typeof o.ok !== "object") return o;
  const shape = (d: Record<string, unknown> | undefined) =>
    d === undefined
      ? undefined
      : {
          ...d,
          version: typeof d.version === "string",
          at: typeof d.at === "string",
        };
  const a = o.ok as Answered & Record<string, unknown>;
  return {
    ok: {
      ...a,
      ...(a.draft === undefined ? {} : { draft: shape(a.draft) }),
      ...(a.current === undefined ? {} : { current: shape(a.current) }),
    },
  };
}

/** A draft on {@link DRAFT_CARD} as both desktops answer it, for no one. */
const DRAFT = (text: string) => ({
  card_id: DRAFT_CARD,
  text,
  to: [],
  version: true,
  at: true,
});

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
  open: { ok: { id: true, shellPid: true } },
  writeUnattached: {
    err: "pty_write: terminal <started> is not attached on this link; a phone reaches a terminal by attaching it",
  },
  attachStarted: {
    ok: { ...OPENED, typingWaitLimitMs: 10_000, connection: true },
  },
  resize: { ok: null },
  write: { ok: null },
  close: { ok: null },
  writeGone: {
    err: `pty-gone: pty_write: terminal ${GONE_PTY} is gone; the desktop no longer has it`,
  },
  closeGone: { ok: null },
  launchDir: { ok: "/work" },
  pushRegister: { ok: null },
  draftNone: { ok: null },
  draftClearNone: { ok: { outcome: "cleared" } },
  draftSaved: { ok: { outcome: "saved", draft: DRAFT("Begun here") } },
  draftSecondFirst: {
    ok: { outcome: "stale", current: DRAFT("Begun here") },
  },
  draftFurther: { ok: { outcome: "saved", draft: DRAFT("Written further") } },
  draftClearOlder: {
    ok: { outcome: "stale", current: DRAFT("Written further") },
  },
  draftClear: { ok: { outcome: "cleared" } },
  draftGone: { ok: null },
  undeclared: {
    err: '"secrets_get" is not declared in Settings > Pairing > What the phone may start',
  },
};
