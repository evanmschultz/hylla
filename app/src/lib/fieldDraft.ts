import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { type BoxBody, DeviceDrafts, type RecoveryStore } from "./deviceDrafts";

/**
 * Text typed into a field is kept until it is sent or the user deletes it
 * (DL-422 item 3). Leaving the screen, the app going to the background, a
 * dropped link and a relaunch all leave it where it was.
 *
 * Kept in Hylla's recovery store (`deviceDrafts.ts`), one record per box: a
 * box is one thing the person sends, and every field of it (its words, who it
 * goes to, its links, its place with the board) is a part of that one record.
 * A write is the page's at once and on disk once the store answers; a box
 * says which (`DeviceDrafts.state`). It is the user's own typed text, in the
 * clear, on the device it was typed on; a field that takes a secret must not
 * use this.
 */

let installed: DeviceDrafts | null = null;

/** The page's recovery store, installed once as the page starts. */
export function installDeviceDrafts(drafts: DeviceDrafts | null): void {
  installed = drafts;
}

/**
 * Installs the page's recovery store over `store` and starts its one load.
 * The page renders at once: each box waits for the load on its own.
 */
export function startDeviceDrafts(store: RecoveryStore): DeviceDrafts {
  const drafts = new DeviceDrafts(store);
  installDeviceDrafts(drafts);
  void drafts.load();
  return drafts;
}

/** The installed store; a field used before it is installed is a defect. */
export function deviceDrafts(): DeviceDrafts {
  if (installed === null) {
    throw new Error("the recovery store is not installed for this page");
  }
  return installed;
}

/** One field's name: the surface, then what on it the text is for. */
export function fieldDraftKey(surface: string, ...ids: string[]): string {
  return [surface, ...ids.map(encodeURIComponent)].join(":");
}

/** The box a field belongs to, and which part of it the field is. */
export interface FieldPlace {
  box: string;
  part: string;
}

const LINKS = "board-links:";

/**
 * Where the field named `key` is kept. Each surface whose box has several
 * fields names them here, so they share one record; a field of any other
 * name is a box of its own.
 */
export function fieldPlace(key: string): FieldPlace {
  if (key.startsWith(LINKS)) {
    // `linksKey` names the text's key as one id, so it arrives encoded.
    const textKey = decodeURIComponent(key.slice(LINKS.length));
    return { box: fieldPlace(textKey).box, part: "links" };
  }
  const [surface, ...ids] = key.split(":");
  const rest = ids.join("/");
  switch (surface) {
    case "board-comment":
      return { box: `comment/${rest}`, part: "text" };
    case "board-comment-to":
      return { box: `comment/${rest}`, part: "to" };
    case "board-answer":
      return { box: `answer/${rest}`, part: "text" };
    case "board-answer-to":
      return { box: `answer/${rest}`, part: "to" };
    case "board-new-card":
      if (ids.length === 1 && ["title", "details", "to"].includes(ids[0])) {
        return { box: "new-card", part: ids[0] };
      }
      break;
    case "board-markup":
      return { box: `markup/${rest}`, part: "text" };
  }
  // A field of no surface above is a box of its own, with one part.
  return { box: `field/${key}`, part: "text" };
}

/** Where a box's place with the board is kept: the box of its text. */
export function placeOf(textKey: string): FieldPlace {
  return { box: fieldPlace(textKey).box, part: "place" };
}

function partOf(body: BoxBody | undefined, part: string): string {
  const v = body?.[part];
  return typeof v === "string" ? v : "";
}

/** The kept text, or "" when none is kept or the store cannot be read. */
export function readFieldDraft(key: string): string {
  return readPart(fieldPlace(key));
}

/** One part of a box, or "" when none is kept. */
export function readPart(place: FieldPlace): string {
  if (installed === null) return "";
  return partOf(installed.read(place.box), place.part);
}

/**
 * Every text kept for a field under `key`, each with the ids that follow
 * `key` in its name. The store is asked, not whoever lists the fields: a
 * list can lose a field whose text is still kept.
 *
 * @returns `null` when the store could not be read, or is still opening.
 *   That is not an empty list: text may be kept there, so a caller must not
 *   say nothing is.
 */
export function readFieldDraftsUnder(
  key: string,
): { ids: string[]; text: string }[] | null {
  if (installed === null) return null;
  const { box, part } = fieldPlace(`${key}:x`);
  const prefix = box.slice(0, box.length - 1);
  const boxes = installed.under(prefix);
  if (boxes === null) return null;
  return boxes
    .map((b) => ({
      ids: b.key.slice(prefix.length).split("/").map(decodeURIComponent),
      text: partOf(b.body, part),
    }))
    .filter((d) => d.text !== "");
}

/**
 * Keeps each `[place, text]` in one change of its box, so the parts of a
 * joined edit (a picked link's words and the link) are never kept apart. An
 * empty text keeps nothing for its part; a box with no part left goes.
 * Throws when the box is paused or no store is installed, so a caller can say
 * the text is not being kept rather than lose it quietly.
 */
export function writeParts(box: string, parts: [string, string][]): void {
  deviceDrafts().update(box, (was) => {
    const next: BoxBody = { ...(was ?? {}) };
    for (const [part, text] of parts) {
      if (text === "") delete next[part];
      else next[part] = text;
    }
    return Object.keys(next).length === 0 ? undefined : next;
  });
}

/** Keeps `text`; an empty field keeps nothing. Throws as `writeParts` does. */
export function writeFieldDraft(key: string, text: string): void {
  const { box, part } = fieldPlace(key);
  writeParts(box, [[part, text]]);
}

/**
 * Keeps several fields of one box in one change: a joined edit. Every key
 * must belong to the same box.
 */
export function writeFieldDrafts(entries: [string, string][]): void {
  const places = entries.map(([key, text]) => ({ ...fieldPlace(key), text }));
  const box = places[0]?.box;
  if (box === undefined) return;
  if (places.some((p) => p.box !== box)) {
    throw new Error("a joined edit spans more than one box");
  }
  writeParts(
    box,
    places.map((p) => [p.part, p.text]),
  );
}

export function clearFieldDraft(key: string): void {
  try {
    writeFieldDraft(key, "");
  } catch {
    // A box that cannot be reached keeps what it had; it says so itself.
  }
}

const NOT_KEPT_ID = "field-draft-not-kept";

/**
 * Says, once however many fields hit it, that what is typed is not being
 * kept, so the person sends it before leaving rather than lose it quietly.
 */
export function warnNotKept(e: unknown): void {
  toast.error("What you type here is not being kept", {
    id: NOT_KEPT_ID,
    description: `Send it before you leave this screen. ${e instanceof Error ? e.message : String(e)}`,
  });
}

/**
 * Calls `onChange` whenever the box of `key` changes outside this field, as
 * when the store's first load answers after the field was shown.
 */
export function useBoxChanges(key: string, onChange: () => void): void {
  const latest = useRef(onChange);
  latest.current = onChange;
  useEffect(() => {
    if (installed === null) return;
    return installed.subscribe(fieldPlace(key).box, () => latest.current());
  }, [key]);
}

/**
 * A field's text, kept under `key` on every change.
 *
 * @returns the text, its setter, and `sent`, called once the text has been
 *   sent: the kept copy is removed then and at no other time
 */
export function useFieldDraft(
  key: string,
): [string, (text: string) => void, () => void] {
  const [text, setText] = useState(() => readFieldDraft(key));
  const warned = useRef(false);
  // A field re-used for another key shows that key's text, never the last one's.
  const shownKey = useRef(key);
  useEffect(() => {
    if (shownKey.current === key) return;
    shownKey.current = key;
    setText(readFieldDraft(key));
  }, [key]);
  // A field shown before the store answered shows what it then holds; a
  // write the store refused or failed is said, once, as a refused write is.
  useBoxChanges(key, () => {
    setText(readFieldDraft(key));
    const state = installed?.state(fieldPlace(key).box);
    if (state?.kind === "not-kept" && !warned.current) {
      warned.current = true;
      warnNotKept(new Error(state.why));
    }
  });

  const set = useCallback(
    (next: string) => {
      setText(next);
      try {
        writeFieldDraft(key, next);
      } catch (e) {
        if (warned.current) return;
        warned.current = true;
        warnNotKept(e);
      }
    },
    [key],
  );
  const sent = useCallback(() => clearFieldDraft(key), [key]);
  return [text, set, sent];
}
