/**
 * What a board draft box holds, and where this device is with the board's
 * copy of it (`boardDraft.tsx`).
 */

import type { DeviceDrafts } from "@/lib/deviceDrafts";
import {
  fieldPaused,
  installedDeviceDrafts,
  placeOf,
  readPart,
  warnNotKept,
  writeParts,
} from "@/lib/fieldDraft";
import type { KanbanDraft, LinkRequest } from "@/lib/hylla";
import { onPairingEnd } from "@/lib/remote/linkStatus";

/** What the box holds. */
export interface Content {
  text: string;
  to: readonly string[];
  links: readonly LinkRequest[];
}

/**
 * Where this device is with the board's copy, kept beside the text so a
 * relaunch knows it too: the version last read or saved (`base`), what the
 * box held then (`synced`), a version sent from this device whose board
 * copy is still to be removed (`sent`), what a save whose answer has not
 * come back carried (`pending`), and whether text was sent from here whose
 * board copy is still to go (`posted`).
 *
 * `pending` is what tells this device's own copy from another device's when
 * a save's answer is lost: a board copy that carries it is this box's text,
 * and once that text is sent it is no draft.
 */
export interface Meta {
  base: string | null;
  synced: string | null;
  sent: string | null;
  pending?: string | null;
  posted?: boolean;
}

export const NO_META: Meta = { base: null, synced: null, sent: null };

/**
 * Where this device keeps a box's place with the board: the `place` part of
 * the box's own record (`fieldDraft.placeOf`), apart from the typed text, so
 * no reader of what is typed counts it as text; in the same record, so the
 * place is never on disk at another generation than the words.
 */
export function readMeta(key: string): Meta {
  return heldPlace(key)?.meta ?? storedMeta(key);
}

function storedMeta(key: string): Meta {
  try {
    const raw: unknown = JSON.parse(readPart(placeOf(key)) || "null");
    if (typeof raw !== "object" || raw === null) return NO_META;
    const m = raw as Record<string, unknown>;
    const str = (v: unknown) => (typeof v === "string" ? v : null);
    return {
      base: str(m.base),
      synced: str(m.synced),
      sent: str(m.sent),
      pending: str(m.pending),
      posted: m.posted === true,
    };
  } catch {
    return NO_META;
  }
}

export function writeMeta(key: string, meta: Meta): void {
  // A place held while the box was shut joins the store's before this one.
  heldPlace(key);
  const pending = meta.pending ?? null;
  const posted = meta.posted === true;
  const empty =
    meta.base === null &&
    meta.synced === null &&
    meta.sent === null &&
    pending === null &&
    !posted;
  const { box, part } = placeOf(key);
  try {
    // Kept as small as it can be: what is not set is left out.
    writeParts(box, [
      [
        part,
        empty
          ? ""
          : JSON.stringify({
              base: meta.base,
              synced: meta.synced,
              sent: meta.sent,
              ...(pending === null ? {} : { pending }),
              ...(posted ? { posted } : {}),
            }),
      ],
    ]);
  } catch (e) {
    holdPlace(key, meta);
    warnNotKept(e);
  }
}

/**
 * A place written while its box is shut (`fieldPaused`): this device's
 * drafts still opening, or not opened. The store takes no write then, and
 * reads as keeping no place, though it may keep one from before. What this
 * page learns of the board meanwhile (a version saved, a sent copy still to
 * go) is held here and read back while the box stays shut, so a send takes
 * the board's copy of its words away and no board read takes them back in.
 */
interface HeldPlace {
  drafts: DeviceDrafts;
  meta: Meta;
  stop: () => void;
}

const heldPlaces = new Map<string, HeldPlace>();

function holdPlace(key: string, meta: Meta): void {
  const drafts = installedDeviceDrafts();
  if (drafts === null || !fieldPaused(key)) return;
  const was = heldPlaces.get(key);
  if (was?.drafts === drafts) {
    was.meta = meta;
    return;
  }
  if (was !== undefined) dropPlace(key, was);
  const h: HeldPlace = { drafts, meta, stop: () => {} };
  heldPlaces.set(key, h);
  // Joined to the store's as the box opens, though no box shows it by then.
  h.stop = drafts.subscribe(placeOf(key).box, () => heldPlace(key));
}

function dropPlace(key: string, h: HeldPlace): void {
  if (heldPlaces.get(key) !== h) return;
  heldPlaces.delete(key);
  h.stop();
}

/**
 * The place held for `key` while its box is shut, or `null`. Once the box is
 * open the held place joins the one the store kept: that one goes with the
 * kept words the box then shows, and a removal the held one owes (a copy of
 * words sent while shut) is added to it, so it is still made after a
 * relaunch.
 */
function heldPlace(key: string): HeldPlace | null {
  const h = heldPlaces.get(key);
  if (h === undefined) return null;
  if (h.drafts !== installedDeviceDrafts()) {
    dropPlace(key, h);
    return null;
  }
  if (fieldPaused(key)) return h;
  dropPlace(key, h);
  const kept = storedMeta(key);
  const joined: Meta = {
    ...kept,
    sent: h.meta.sent ?? kept.sent,
    pending: h.meta.pending ?? kept.pending ?? null,
    posted: h.meta.posted === true || kept.posted === true,
  };
  if (JSON.stringify(joined) !== JSON.stringify(kept)) writeMeta(key, joined);
  return null;
}

// A pairing's end forgets every place with the drafts.
onPairingEnd(() => {
  for (const [key, h] of heldPlaces) dropPlace(key, h);
});

export function signature(c: Content): string {
  return JSON.stringify([c.text, c.to, c.links]);
}

/** The signature of what a board copy holds, as `signature` writes it. */
export function signatureOf(draft: KanbanDraft): string {
  return signature({
    text: draft.text,
    to: draft.to,
    links: draft.links ?? [],
  });
}

/** Whether a box or a board copy holds anything of the person's: words or links. */
export function holds(c: {
  text: string;
  links?: readonly LinkRequest[];
}): boolean {
  return c.text.trim() !== "" || (c.links?.length ?? 0) > 0;
}

/** Whether `c` holds anything the board does not have as `meta` says. */
export function changed(c: Content, meta: Meta): boolean {
  if (meta.synced === null) return holds(c);
  return signature(c) !== meta.synced;
}
