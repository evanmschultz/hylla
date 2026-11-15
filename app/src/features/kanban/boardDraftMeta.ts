/**
 * What a board draft box holds, and where this device is with the board's
 * copy of it (`boardDraft.tsx`).
 */

import { placeOf, readPart, warnNotKept, writeParts } from "@/lib/fieldDraft";
import type { KanbanDraft, LinkRequest } from "@/lib/hylla";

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
    warnNotKept(e);
  }
}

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
