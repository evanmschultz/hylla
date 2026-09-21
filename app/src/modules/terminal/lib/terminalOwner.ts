/**
 * Who holds a terminal, as both ends draw it. The desktop decides and emits;
 * a phone's `listen` rides that same desktop, so one emit reaches both apps.
 * `TERMINAL_OWNER_EVENT` in `src-tauri/src/lib.rs` is the twin.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export const TERMINAL_OWNER_EVENT = "hylla:terminal-owner";

/** `share.rs`: connection ids start at 1, so 0 can only be the machine itself. */
export const DESKTOP_CONNECTION = 0;

export type Holder = { device: string; connection: number };

export type Ownership = {
  pty: number;
  /** Null means nobody holds it: either side may type with no wait at all. */
  holder: Holder | null;
  holdMs: number;
};

/** Where the view drawing a terminal stands on it. */
export type OwnerState =
  | { held: "nobody" }
  | { held: "me" }
  | { held: "them"; device: string };

export const FREE: OwnerState = { held: "nobody" };

/**
 * This app's connection, as the desktop numbers it. A desktop window never
 * travels through a connection, so it keeps the machine's own id; a phone
 * learns its own from the attach reply and says so here.
 */
let mine = DESKTOP_CONNECTION;

export function rememberMyConnection(connection: number): void {
  mine = connection;
}

export function myConnection(): number {
  return mine;
}

function stateOf(owner: Ownership | null): OwnerState {
  if (!owner?.holder) return FREE;
  if (owner.holder.connection === mine) return { held: "me" };
  return { held: "them", device: owner.holder.device };
}

function ownershipOf(raw: unknown): Ownership | null {
  const o = raw as Partial<Ownership> | null;
  if (!o || typeof o.pty !== "number" || typeof o.holdMs !== "number") {
    return null;
  }
  const holder = o.holder ?? null;
  if (holder && typeof holder.connection !== "number") return null;
  return { pty: o.pty, holder, holdMs: o.holdMs };
}

/**
 * Draws `pty`'s holder until the returned call. Three things keep a view from
 * being stranded dim by a device that went away: the desktop frees a held
 * session when its link ends and SAYS so, this decays a holder nobody has
 * renewed within its own declared hold, and typing at the desktop is never
 * refused, so the machine the user is sitting at takes its terminal back by
 * using it. A Mac left unusable because a phone in another room holds its
 * terminal is the worst outcome this design can produce, and none of the three
 * needs the phone to be reachable.
 */
export function watchTerminalOwner(
  pty: number,
  draw: (state: OwnerState) => void,
): () => void {
  let live = true;
  let told = false;
  let decay: ReturnType<typeof setTimeout> | undefined;

  const show = (owner: Ownership | null): void => {
    if (!live) return;
    told = true;
    clearTimeout(decay);
    decay = undefined;
    const state = stateOf(owner);
    draw(state);
    // ONLY the other end's hold decays, and the asymmetry is the whole safety
    // property: a device that went away must not strand this view, while this
    // device's own hold can strand nobody. Undecayed, "yours" reads as "this
    // terminal is following you" and holds until the other side takes it —
    // decayed, it would blink out between keystrokes and mean nothing.
    if (state.held === "them" && owner?.holder && owner.holdMs > 0) {
      decay = setTimeout(() => {
        if (live) draw(FREE);
      }, owner.holdMs);
    }
  };

  // Read on mount, so a view does not wait for a keystroke to learn where it
  // stands. A desktop with no link declared answers null, which reads as free.
  invoke<unknown>("terminal_owner", { id: pty }).then(
    (raw) => {
      // A word that already landed is newer than this read, whichever way it
      // went: a release read back as a stale holder would dim a free view.
      if (!told) show(ownershipOf(raw));
    },
    () => {},
  );

  const stop = listen<unknown>(TERMINAL_OWNER_EVENT, (event) => {
    const owner = ownershipOf(event.payload);
    if (owner?.pty === pty) show(owner);
  });

  return () => {
    live = false;
    clearTimeout(decay);
    void stop.then((off) => off()).catch(() => {});
  };
}

/**
 * Takes the terminal by pointer, which is a person saying with a tap what a
 * keystroke says. NEVER reached from a hotkey: ownership moves on bytes going
 * into the session or on this, and a shortcut the app handles does neither.
 */
export function takeTerminal(pty: number): Promise<void> {
  return invoke<void>("terminal_take", { id: pty });
}
