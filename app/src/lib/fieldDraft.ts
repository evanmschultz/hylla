import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import {
  type BoxBody,
  DeviceDrafts,
  type MoveProblem,
  type OlderBox,
  pausedWhy,
  type RecoveryStore,
} from "./deviceDrafts";
import { sayPairingEndLeft } from "./pairingEndLeft";
import { onPairingEnd } from "./remote/linkStatus";
import { asideOwner, setAsideKept } from "./setAside";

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
 * The page renders at once: each box waits for the load on its own. Every
 * draft an older build kept in the web view's storage is moved in with that
 * load; one left behind is said, since its words are still there.
 */
export function startDeviceDrafts(
  store: RecoveryStore,
  older: () => Storage | null = webStorage,
): DeviceDrafts {
  const drafts = new DeviceDrafts(store, () => olderDrafts(older()));
  installDeviceDrafts(drafts);
  void drafts.load().then(() => {
    if (drafts.loadFailure() !== null) sayNotOpened(drafts);
  });
  void drafts.moved().then(sayNotMoved);
  return drafts;
}

const NOT_OPENED_ID = "field-draft-not-opened";
/** What the page says while the store has not opened. */
export const NOT_OPENED_TITLE = "Your saved drafts could not be opened";

/**
 * Says the store did not open, and offers to try again: until it opens every
 * box is paused and shows nothing kept. A phone asks before its store has
 * opened (`mobile/src-tauri/src/recovery.rs`), so a second try often opens it.
 * A try that opens it shows every box's kept words; one that fails says so
 * again, with why.
 */
function sayNotOpened(drafts: DeviceDrafts): void {
  const why = drafts.loadFailure();
  if (why === null) return;
  console.error(`[hylla] the recovery store did not open: ${why}`);
  toast.error(NOT_OPENED_TITLE, {
    id: NOT_OPENED_ID,
    duration: Number.POSITIVE_INFINITY,
    description: `What you type is not kept until they open. ${why}`,
    action: {
      label: "Try again",
      onClick: (event) => {
        // Kept up while it tries, so focus stays on it and a failed try is
        // said in the same place.
        event.preventDefault();
        void drafts.retry().then(() => {
          if (drafts.loadFailure() === null) toast.dismiss(NOT_OPENED_ID);
          else sayNotOpened(drafts);
        });
      },
    },
  });
}

/** Where an older build kept each field's typed text. */
export const OLDER_FIELD_PREFIX = "hylla:field-draft:";
/** Where an older build kept a box's place with the board. */
export const OLDER_PLACE_PREFIX = "hylla:board-draft:";
/** Where an older build kept the phone editor's unsaved edits, per file path. */
export const OLDER_EDITOR_PREFIX = "hylla:editor-draft:";
/**
 * The box of the phone editor's unsaved edits to one file is this, then the
 * file's path. Its one part, `draft`, holds the edits as the older build kept
 * them (`modules/editor/lib/drafts.ts`), so a moved copy reads as a new one.
 */
export const EDITOR_BOX_PREFIX = "editor/";
export const EDITOR_DRAFT_PART = "draft";

function webStorage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

/**
 * Every box an older build kept in `storage`, each part where the store keeps
 * it now: its text, recipients and links under their field names, its place
 * with the board under the text's name, and the phone editor's unsaved edits
 * to each file in that file's own box. `forget` removes only what still
 * holds what was moved, so words written there since are never removed.
 *
 * @throws when the storage cannot be read; nothing is moved then.
 */
export async function olderDrafts(
  storage: Storage | null,
): Promise<OlderBox[]> {
  if (storage === null) return [];
  const boxes = new Map<string, { body: BoxBody; held: [string, string][] }>();
  for (let i = 0; i < storage.length; i++) {
    const name = storage.key(i);
    if (name === null) continue;
    const place = name.startsWith(OLDER_FIELD_PREFIX)
      ? fieldPlace(name.slice(OLDER_FIELD_PREFIX.length))
      : name.startsWith(OLDER_PLACE_PREFIX)
        ? placeOf(name.slice(OLDER_PLACE_PREFIX.length))
        : name.startsWith(OLDER_EDITOR_PREFIX)
          ? {
              box: EDITOR_BOX_PREFIX + name.slice(OLDER_EDITOR_PREFIX.length),
              part: EDITOR_DRAFT_PART,
            }
          : null;
    if (place === null) continue;
    const value = storage.getItem(name);
    if (value === null || value === "") continue;
    const box = boxes.get(place.box) ?? { body: {}, held: [] };
    box.body[place.part] = value;
    box.held.push([name, value]);
    boxes.set(place.box, box);
  }
  const out: OlderBox[] = [];
  for (const [key, { body, held }] of boxes) {
    held.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    out.push({
      key,
      body,
      movedFrom: copyName(JSON.stringify(held)),
      forget: () => {
        for (const [name, value] of held) {
          if (storage.getItem(name) === value) storage.removeItem(name);
        }
      },
    });
  }
  return out;
}

const FNV_OFFSET = 0xcbf29ce484222325n;
const FNV_PRIME = 0x100000001b3n;
const U64 = (1n << 64n) - 1n;

/**
 * Names an older copy by FNV-1a 64 over its UTF-8, as 16 hex digits: enough
 * to tell the copy a launch moved from one written since, and synchronous, so
 * no web view without `crypto.subtle` is left unable to move.
 */
function copyName(text: string): string {
  let hash = FNV_OFFSET;
  for (const b of new TextEncoder().encode(text)) {
    hash ^= BigInt(b);
    hash = (hash * FNV_PRIME) & U64;
  }
  return hash.toString(16).padStart(16, "0");
}

const NOT_MOVED_ID = "field-draft-not-moved";

/** Says every older draft left where it was, and why, so none is lost quietly. */
function sayNotMoved(problems: MoveProblem[]): void {
  if (problems.length === 0) return;
  for (const p of problems) {
    console.error(`[hylla] older draft ${p.key} not moved: ${p.why}`);
  }
  toast.error("Some drafts from an older version were not moved", {
    id: NOT_MOVED_ID,
    duration: Number.POSITIVE_INFINITY,
    description: `Their words are still on this device. ${problems
      .map((p) => p.why)
      .join(" ")}`,
  });
}

/** The editor's record of closed notices: file paths of that computer. */
const OLDER_NOTICE_CLOSED_KEY = "hylla:editor-draft-notice-closed";

/** What the phone says when a pairing's end leaves unsent text here. */
export const NOT_DELETED_TITLE = "Hylla could not delete your unsent text";

/**
 * Deletes every unsent text this device keeps, as a pairing ends (the
 * developer's sign-out ruling): every box of the recovery store, and every
 * copy an older build left in the web view's storage. Until
 * `reopenDeviceDrafts`, a change to any box keeps nothing, so a screen still
 * closing, or a save armed before, writes none of it back. A text that stays
 * is said, with why, to the screen a sign-out lands on, through
 * `sayPairingEndLeft`. Only the phone ends a pairing.
 */
export async function forgetDeviceDrafts(): Promise<void> {
  const drafts = installed;
  const left: string[] = [];
  try {
    forgetOlderCopies(webStorage());
  } catch (e) {
    left.push(
      `An older version's copy could not be deleted: ${e instanceof Error ? e.message : String(e)}`,
    );
  }
  if (drafts !== null) {
    for (const p of await drafts.forgetAll()) {
      console.error(`[hylla] draft ${p.key} not deleted: ${p.why}`);
      left.push(p.why);
    }
  }
  const description =
    left.length === 0
      ? null
      : `Some of it stays on this device. ${[...new Set(left)].join(" ")}`;
  sayPairingEndLeft("drafts", description);
}
onPairingEnd(() => void forgetDeviceDrafts());

/** Keeps what is typed again, as a new pairing starts. */
export function reopenDeviceDrafts(): void {
  installed?.reopen();
}

/** Removes every draft an older build kept in `storage`. */
function forgetOlderCopies(storage: Storage | null): void {
  if (storage === null) return;
  const names: string[] = [];
  for (let i = 0; i < storage.length; i++) {
    const name = storage.key(i);
    if (
      name !== null &&
      (name.startsWith(OLDER_FIELD_PREFIX) ||
        name.startsWith(OLDER_PLACE_PREFIX) ||
        name.startsWith(OLDER_EDITOR_PREFIX) ||
        name === OLDER_NOTICE_CLOSED_KEY)
    ) {
      names.push(name);
    }
  }
  for (const name of names) storage.removeItem(name);
}

/** The installed store, or `null` on a page that installed none. */
export function installedDeviceDrafts(): DeviceDrafts | null {
  return installed;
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
  // A store that never opened is said once, with its way to try again.
  if (installed !== null && installed.loadFailure() !== null) {
    sayNotOpened(installed);
    return;
  }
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
 * Whether the box of the field named `key` cannot be read or changed now:
 * its store is still opening, or did not open. What it reads then is not
 * what it keeps, so nothing may be decided from it.
 */
export function fieldPaused(key: string): boolean {
  if (installed === null) return false;
  return pausedWhy(installed.state(fieldPlace(key).box)) !== null;
}

/**
 * How a field's text was set. `typed: false` is text the page put there,
 * such as the board's copy taken into the box: it is not the person's, so it
 * never goes into the store over what the store keeps once it opens.
 */
export interface FieldSet {
  typed: boolean;
}

/**
 * A field's text, kept under `key` on every change.
 *
 * @returns the text, its setter, and `sent`, called once the text has been
 *   sent: the kept copy is removed then and at no other time
 */
export function useFieldDraft(
  key: string,
): [string, (text: string, how?: FieldSet) => void, () => void] {
  const [text, setText] = useState(() => readFieldDraft(key));
  const warned = useRef(false);
  // What the person typed while the box was paused (still opening, or its
  // store not opened), which the store has not taken. It is the newest text
  // of this box: a page writes nothing until its load answers, so whatever
  // the store held was written before these words were typed. Text the page
  // put in is never this: the store's kept words may be newer than it.
  const unkept = useRef<string | null>(null);
  // The kept words are on their way to disk as an aside: the typed words
  // wait as unkept, and nothing is written over the kept ones meanwhile.
  const asiding = useRef(false);
  // The kept words on disk as an aside, which the typed words may go over.
  const keptAside = useRef<string | null>(null);
  // A field re-used for another key shows that key's text, never the last one's.
  const shownKey = useRef(key);
  useEffect(() => {
    if (shownKey.current === key) return;
    shownKey.current = key;
    unkept.current = null;
    keptAside.current = null;
    setText(readFieldDraft(key));
  }, [key]);
  const warnOnce = useCallback((e: unknown): void => {
    if (warned.current) return;
    warned.current = true;
    warnNotKept(e);
  }, []);
  /**
   * Writes the unkept typed words over what the store keeps for the box,
   * once the kept words, when other and not blank, are set aside on disk.
   * Runs from the box's listener and from the aside's answer, never within
   * a write of its own box's, so no write calls it again.
   */
  const keepTyped = useCallback((): void => {
    const typed = unkept.current;
    if (typed === null || asiding.current || installed === null) return;
    if (fieldPaused(key)) return;
    const kept = readFieldDraft(key);
    if (kept === typed || kept.trim() === "" || kept === keptAside.current) {
      try {
        if (kept !== typed) writeFieldDraft(key, typed);
        unkept.current = null;
        keptAside.current = null;
        warned.current = false;
      } catch (e) {
        warnOnce(e);
      }
      return;
    }
    asiding.current = true;
    setAsideKept(
      installed,
      asideOwner(fieldPlace(key).box),
      kept,
      "kept-before-typing",
    ).then(
      () => {
        asiding.current = false;
        // Shown for another key since: this box's words wait for its turn.
        if (shownKey.current !== key) return;
        keptAside.current = kept;
        // Kept words that changed meanwhile are set aside in their turn.
        keepTyped();
      },
      (e: unknown) => {
        asiding.current = false;
        warnOnce(e);
      },
    );
  }, [key, warnOnce]);
  // A field shown before the store answered shows what it then holds; a
  // write the store refused or failed is said, once, as a refused write is.
  useBoxChanges(key, () => {
    // The aside's answer decides what the box keeps; until then the screen
    // shows what was typed.
    if (asiding.current) return;
    const box = fieldPlace(key).box;
    const typed = unkept.current;
    if (typed !== null && typed !== "") {
      // Still paused, the store shows nothing for the box yet, and what is
      // on screen is the only copy of the words, so it stays. Open, the
      // typed words go into the store and stay on screen; what it held may
      // be other words of the person's, so they are set aside first.
      keepTyped();
      setText(typed);
      return;
    }
    // Nothing typed while paused, or typed and wiped again: nothing of the
    // person's is lost by showing what the store keeps.
    unkept.current = null;
    setText(readFieldDraft(key));
    const state = installed?.state(box);
    if (state?.kind === "not-kept" && !warned.current) {
      warned.current = true;
      warnNotKept(new Error(state.why));
    }
  });

  const set = useCallback(
    (next: string, how?: FieldSet) => {
      // Only an explicit `typed: false` is the page's: a handler that passes
      // something else along is still the person typing.
      const typed = how?.typed !== false;
      setText(next);
      // The kept words are not on disk as an aside yet: the newest typed
      // words wait for them, and are written once they are.
      if (asiding.current) {
        unkept.current = typed ? next : null;
        return;
      }
      try {
        writeFieldDraft(key, next);
        unkept.current = null;
      } catch (e) {
        // Put in by the page, the words on screen are no longer the person's:
        // once the store opens it shows what it keeps.
        unkept.current = typed ? next : null;
        if (!typed) return;
        if (warned.current) return;
        warned.current = true;
        warnNotKept(e);
      }
    },
    [key],
  );
  const sent = useCallback(() => {
    // Sent while the kept words go to disk: the box is cleared once they are.
    if (asiding.current) unkept.current = "";
    else clearFieldDraft(key);
  }, [key]);
  return [text, set, sent];
}
