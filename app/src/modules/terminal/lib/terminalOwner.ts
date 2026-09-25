/**
 * Who has control of a terminal, as both ends draw it. The desktop decides and
 * emits; a phone's `listen` rides that same desktop, so one emit reaches both
 * apps. `TERMINAL_OWNER_EVENT` in `src-tauri/src/lib.rs` is the twin.
 */

import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export const TERMINAL_OWNER_EVENT = "hylla:terminal-owner";

/** `share.rs`: connection ids start at 1, so 0 can only be the machine itself. */
export const DESKTOP_CONNECTION = 0;

/** The desktop as a phone names it: the server's own label speaks as the Mac. */
export const DESKTOP_NAME = "Desktop";

export type Holder = { device: string; connection: number };

export type Ownership = {
  pty: number;
  /** Mid-burst typist; the other side's keystrokes wait out `holdMs`. */
  holder: Holder | null;
  holdMs: number;
  /**
   * Whoever used the terminal last; it is sized to them and stays theirs
   * until the other side uses it. Null leaves it the desktop's.
   */
  owner: Holder | null;
};

/** Where the view drawing a terminal stands on it. */
export type OwnerState =
  | { held: "nobody" }
  | { held: "me" }
  | { held: "them"; device: string };

export const FREE: OwnerState = { held: "nobody" };

/**
 * This app's connection, as the desktop numbers it. A desktop window never
 * travels through a connection, so it keeps the machine's own id; a phone does
 * not know its own until the attach reply says, and until then is no one.
 */
let mine: number | null = isPhoneBuild() ? null : DESKTOP_CONNECTION;
const redraws = new Set<() => void>();

export function rememberMyConnection(connection: number): void {
  mine = connection;
  for (const redraw of redraws) redraw();
}

export function myConnection(): number | null {
  return mine;
}

function stateOf(word: Ownership | null): OwnerState {
  const owner = word?.owner ?? null;
  const ownerId = owner?.connection ?? DESKTOP_CONNECTION;
  if (ownerId === mine) return owner === null ? FREE : { held: "me" };
  return {
    held: "them",
    device:
      ownerId === DESKTOP_CONNECTION
        ? DESKTOP_NAME
        : (owner?.device ?? DESKTOP_NAME),
  };
}

function holderOf(raw: unknown): Holder | null | undefined {
  if (raw === null || raw === undefined) return null;
  const h = raw as Partial<Holder>;
  if (typeof h.connection !== "number" || typeof h.device !== "string") {
    return undefined;
  }
  return { connection: h.connection, device: h.device };
}

function ownershipOf(raw: unknown): Ownership | null {
  const o = raw as Partial<Ownership> | null;
  if (!o || typeof o.pty !== "number" || typeof o.holdMs !== "number") {
    return null;
  }
  const holder = holderOf(o.holder);
  const owner = holderOf(o.owner);
  if (holder === undefined || owner === undefined) return null;
  return { pty: o.pty, holder, holdMs: o.holdMs, owner };
}

/**
 * Draws who has `pty` until the returned call. Nothing here decays: the side
 * that lost control stays blurred until someone uses the terminal, and the
 * desktop's own typing is never refused, so a phone gone quiet in another room
 * never leaves the Mac unusable — only marked until its next keystroke.
 */
export function watchTerminalOwner(
  pty: number,
  draw: (state: OwnerState) => void,
): () => void {
  let live = true;
  let told = false;
  let last: Ownership | null = null;

  const show = (word: Ownership | null): void => {
    if (!live) return;
    told = true;
    last = word;
    draw(stateOf(word));
  };
  const redraw = () => {
    if (live && told) draw(stateOf(last));
  };
  redraws.add(redraw);

  // Read on mount, so a view does not wait for a keystroke to learn where it
  // stands. A desktop with no link declared answers null: the desktop's own.
  invoke<unknown>("terminal_owner", { id: pty }).then(
    (raw) => {
      // A word that already landed is newer than this read, whichever way it
      // went.
      if (!told) show(ownershipOf(raw));
    },
    () => {
      if (!told) show(null);
    },
  );

  const stop = listen<unknown>(TERMINAL_OWNER_EVENT, (event) => {
    const word = ownershipOf(event.payload);
    if (word?.pty === pty) show(word);
  });

  return () => {
    live = false;
    redraws.delete(redraw);
    void stop.then((off) => off()).catch(() => {});
  };
}

/**
 * Takes the terminal by pointer, which is a person saying with a tap what a
 * keystroke says. NEVER reached from a hotkey: ownership moves on bytes going
 * into the session or on this, and a shortcut the app handles does neither.
 * Rejects with the desktop's refusal, which the caller must show.
 */
export function takeTerminal(pty: number): Promise<void> {
  return invoke<void>("terminal_take", { id: pty });
}
