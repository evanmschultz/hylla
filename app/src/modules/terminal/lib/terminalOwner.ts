/**
 * Who has control of a terminal, as both ends draw it. The desktop decides and
 * emits; a phone's `listen` rides that same desktop, so one emit reaches both
 * apps. `TERMINAL_OWNER_EVENT` in `src-tauri/src/lib.rs` is the twin.
 */

import { onLinkStatus } from "@/lib/remote/linkStatus";
import {
  ListenRefused,
  sayListenRefused,
} from "@/modules/notices/listenRefused";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export const TERMINAL_OWNER_EVENT = "hylla:terminal-owner";

/** Whether this page has said its owner listen was refused. */
let ownerRefusalSaid = false;

/** `share.rs`: connection ids start at 1, so 0 can only be the machine itself. */
export const DESKTOP_CONNECTION = 0;

/** The desktop as a phone names it: the server's own label speaks as the Mac. */
export const DESKTOP_NAME = "Desktop";

/**
 * `DESKTOP_DEVICE` in `share.rs`, which is the source of truth. It arrives as
 * free text inside a refusal string, so only the word matches it — and a rename
 * there would otherwise leave both suites green while showing a reader the raw
 * Rust label. `a_reader_maps_the_desktops_own_label_onto_its_own_word` locks it.
 */
export const DESKTOP_DEVICE = "this Mac";

export type Holder = { device: string; connection: number };

/** A grid, in cells. */
export type Screen = { cols: number; rows: number };

export type Ownership = {
  pty: number;
  /** Mid-burst typist; the other side's keystrokes wait out `holdMs`. */
  holder: Holder | null;
  holdMs: number;
  /**
   * Whoever used the terminal last; it is sized to them and stays theirs
   * until the other side uses it. Null is nobody: the window that opened it
   * sizes it.
   */
  owner: Holder | null;
  /**
   * The size the PTY is at now. One PTY, one size: the side that does not own
   * the terminal has no other way to learn its grid moved, and a grid at a size
   * the PTY is not at wraps every line at the wrong column.
   */
  size: Screen | null;
};

/** Where the view drawing a terminal stands on it. */
export type OwnerState =
  | { held: "nobody" }
  | { held: "me" }
  | {
      held: "them";
      device: string;
      /** Its connection, so a view can tell whether that device is on the link. */
      connection: number;
    };

export const FREE: OwnerState = { held: "nobody" };

/**
 * This app's connection, as the desktop numbers it. A desktop window never
 * travels through a connection, so it keeps the machine's own id; a phone does
 * not know its own until the attach reply says, and until then is no one.
 */
let mine: number | null = isPhoneBuild() ? null : DESKTOP_CONNECTION;
const redraws = new Set<() => void>();
const rereads = new Set<() => void>();

/**
 * A new connection, the first included, is where the desktop may have just
 * given this device control: as it attaches a terminal this device opened
 * (DL-657), or by moving its control onto a reconnect (DL-660). The word
 * saying so may have gone with an old link, landed before a view listened,
 * or been read before the attach, so every view asks again.
 */
export function rememberMyConnection(connection: number): void {
  const moved = mine !== connection;
  mine = connection;
  for (const redraw of redraws) redraw();
  if (moved) for (const reread of rereads) reread();
}

export function myConnection(): number | null {
  return mine;
}

/**
 * Whether a device that is NOT this one owns the terminal. What follows from it
 * is the whole of "one PTY, one size": this window may neither size the PTY nor
 * size its own grid until control comes back.
 *
 * A terminal nobody has used is no other device's: the window that opened it
 * sizes it. Drawn, a phone shows such a terminal as the computer's, but a
 * phone that read it so here would never size its own terminals, whose owner
 * stays empty for as long as only the phone types into them.
 */
export function ownedByAnother(word: Ownership | null): boolean {
  if (!word?.owner) return false;
  return stateOf(word).held === "them";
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
    connection: ownerId,
  };
}

/**
 * A terminal at a glance, for a list row: whether anyone else is in it. Typing
 * outranks control, since it is what is happening now.
 */
export type Glance =
  | { kind: "free" }
  | { kind: "mine" }
  | {
      kind: "theirs";
      /** The other device's label, or null for the computer itself. */
      device: string | null;
      typing: boolean;
    };

export function glanceOf(word: Ownership | null): Glance {
  const typist = word?.holder ?? null;
  if (typist !== null && typist.connection !== mine) {
    return {
      kind: "theirs",
      device: typist.connection === DESKTOP_CONNECTION ? null : typist.device,
      typing: true,
    };
  }
  const owner = word?.owner ?? null;
  // A terminal nobody has used since it was shared is nobody's: a list where
  // every untouched row named the computer would say nothing about any of them.
  if (owner === null) return { kind: "free" };
  if (owner.connection === mine) return { kind: "mine" };
  return {
    kind: "theirs",
    device: owner.connection === DESKTOP_CONNECTION ? null : owner.device,
    typing: false,
  };
}

/** `pty` at a glance until the returned call; null before the first word. */
export function watchGlance(
  pty: number,
  draw: (glance: Glance) => void,
): () => void {
  let told = false;
  let last: Ownership | null = null;
  const redraw = () => {
    if (told) draw(glanceOf(last));
  };
  redraws.add(redraw);
  // The computer says when a burst starts and renews it while it lasts, never
  // when it ends: the hold simply runs out. So does "typing" here.
  let burst: ReturnType<typeof setTimeout> | null = null;
  const stop = watchOwnership(pty, (word) => {
    told = true;
    last = word;
    if (burst !== null) clearTimeout(burst);
    burst = null;
    if (word?.holder) {
      burst = setTimeout(() => {
        burst = null;
        if (last !== null) last = { ...last, holder: null };
        redraw();
      }, word.holdMs);
    }
    draw(glanceOf(word));
  });
  return () => {
    if (burst !== null) clearTimeout(burst);
    redraws.delete(redraw);
    stop();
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

/** Zero cells is not a grid, so it is read as no size rather than applied. */
function screenOf(raw: unknown): Screen | null | undefined {
  if (raw === null || raw === undefined) return null;
  const s = raw as Partial<Screen>;
  if (typeof s.cols !== "number" || typeof s.rows !== "number")
    return undefined;
  if (!(s.cols > 0) || !(s.rows > 0)) return null;
  return { cols: s.cols, rows: s.rows };
}

function ownershipOf(raw: unknown): Ownership | null {
  const o = raw as Partial<Ownership> | null;
  if (!o || typeof o.pty !== "number" || typeof o.holdMs !== "number") {
    return null;
  }
  const holder = holderOf(o.holder);
  const owner = holderOf(o.owner);
  const size = screenOf(o.size);
  if (holder === undefined || owner === undefined || size === undefined) {
    return null;
  }
  return { pty: o.pty, holder, holdMs: o.holdMs, owner, size };
}

/**
 * Every word about `pty` until the returned call, as the desktop sends it.
 * Reads once on subscribe, so a caller does not wait for a keystroke to learn
 * where it stands. A desktop with no link declared answers null: its own.
 */
export function watchOwnership(
  pty: number,
  word: (w: Ownership | null) => void,
): () => void {
  let live = true;
  let told = 0;

  const show = (next: Ownership | null): void => {
    if (!live) return;
    told += 1;
    word(next);
  };

  let reads = 0;
  const read = (): void => {
    const asked = told;
    const n = ++reads;
    invoke<unknown>("terminal_owner", { id: pty }).then(
      (raw) => {
        // A word that already landed is newer than this read, whichever way
        // it went, and so is the answer to a later read.
        if (told === asked && n === reads) show(ownershipOf(raw));
      },
      () => {
        if (told === 0) show(null);
      },
    );
  };
  read();
  rereads.add(read);

  const heard = (next: Ownership): void => {
    if (next.pty === pty) show(next);
  };
  takes.add(heard);

  // Words sent while the link was down never arrive, so a new link reads again.
  const offLink = onLinkStatus((status) => {
    if (status === "live") read();
  });

  // A refused listen is said at once: a rejection left until cleanup is an
  // unhandled one. The reads above still keep the owner current.
  const stop = listen<unknown>(TERMINAL_OWNER_EVENT, (event) => {
    const next = ownershipOf(event.payload);
    if (next !== null) heard(next);
  }).catch((e: unknown) => {
    // Once a page: every watcher asks, and a notice the person closed stays
    // closed.
    if (!ownerRefusalSaid) {
      ownerRefusalSaid = true;
      sayListenRefused(
        new ListenRefused(
          TERMINAL_OWNER_EVENT,
          "a change of who holds this terminal will not be heard",
          {
            title: "Hylla cannot hear who holds a terminal.",
            body: "If someone else takes a terminal, this screen may show it late.",
          },
          e,
        ),
      );
    }
    return () => {};
  });

  return () => {
    live = false;
    rereads.delete(read);
    takes.delete(heard);
    offLink();
    void stop.then((off) => off()).catch(() => {});
  };
}

/**
 * How long the burst of the typist on `connection` still holds `pty`, read
 * from the desktop now, or null once it does not (it went quiet, someone else
 * typed, or the desktop could not say). A late or lost renewal says nothing
 * about whether typing stopped; this answer does.
 */
export async function holdingNow(
  pty: number,
  connection: number,
): Promise<number | null> {
  const word = ownershipOf(
    await invoke<unknown>("terminal_owner", { id: pty }),
  );
  return word?.holder?.connection === connection ? word.holdMs : null;
}

/** Every watcher, so a take's own answer is drawn like the event it matches. */
const takes = new Set<(w: Ownership) => void>();

/**
 * Draws who has `pty` until the returned call. Nothing here decays: the side
 * that lost control stays blurred until someone uses the terminal, and the
 * desktop's own typing is never refused, so a phone gone quiet in another room
 * never leaves the Mac unusable — only marked until its next keystroke.
 * `heard` gets every word as it comes, renewals included, which `draw` never
 * sees apart: a renewal changes nobody's control, only how long a burst runs.
 */
export function watchTerminalOwner(
  pty: number,
  draw: (state: OwnerState) => void,
  heard?: (word: Ownership | null) => void,
): () => void {
  let told = false;
  let last: Ownership | null = null;

  const redraw = () => {
    if (told) draw(stateOf(last));
  };
  redraws.add(redraw);

  const stop = watchOwnership(pty, (word) => {
    told = true;
    last = word;
    heard?.(word);
    draw(stateOf(word));
  });

  return () => {
    redraws.delete(redraw);
    stop();
  };
}

/** Views that show a refused keystroke for the terminal they cover. */
const typingRefusals = new Set<(pty: number, refusal: string) => boolean>();

/**
 * A keystroke on `pty` the desktop refused with a hold (DL-686 item 1): the
 * cover over that terminal says so in the words a refused click gets. True
 * when a view showed it. With no cover up, the refusal standing on the
 * terminal (`heldRefusal.ts`) is what the cover says once it comes up.
 */
export function sayTypingRefused(pty: number, refusal: string): boolean {
  let shown = false;
  for (const show of [...typingRefusals]) shown = show(pty, refusal) || shown;
  return shown;
}

/** Hears every refused keystroke until the returned call. */
export function onTypingRefused(
  show: (pty: number, refusal: string) => boolean,
): () => void {
  typingRefusals.add(show);
  return () => {
    typingRefusals.delete(show);
  };
}

/**
 * Takes the terminal by pointer, which is a person saying with a tap what a
 * keystroke says. NEVER reached from a hotkey: ownership moves on bytes going
 * into the session or on this, and a shortcut the app handles does neither.
 * Rejects with the desktop's refusal, which the caller must show. A phone's
 * take answers with the new owner, which is drawn even if the event is lost.
 */
export async function takeTerminal(pty: number): Promise<void> {
  const next = ownershipOf(await invoke<unknown>("terminal_take", { id: pty }));
  if (next === null) return;
  for (const draw of [...takes]) draw(next);
}
