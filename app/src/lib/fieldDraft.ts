import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

/**
 * Text typed into a field is kept until it is sent or the user deletes it
 * (DL-422 item 3). Leaving the screen, the app going to the background, a
 * dropped link and a relaunch all leave it where it was.
 *
 * Kept in this device's `localStorage`, as the editor's unsaved buffers are
 * (`modules/editor/lib/drafts.ts`). A write there is in the page's store when
 * the call returns, so a field can save on every key with nothing of its own
 * to flush. The web view puts it on disk in its own time, so a returned write
 * is no proof the text outlives an app ended at once: nothing here may say
 * it does. It is the user's own typed text, in the clear, on
 * the device it was typed on; a field that takes a secret must not use this.
 */
const PREFIX = "hylla:field-draft:";

/** One field's name: the surface, then what on it the text is for. */
export function fieldDraftKey(surface: string, ...ids: string[]): string {
  return [surface, ...ids.map(encodeURIComponent)].join(":");
}

function storage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

/** The kept text, or "" when none is kept or the store cannot be read. */
export function readFieldDraft(key: string): string {
  try {
    return storage()?.getItem(PREFIX + key) ?? "";
  } catch {
    return "";
  }
}

/**
 * Every text kept for a field under `key`, each with the ids that follow
 * `key` in its name. The store is asked, not whoever lists the fields: a
 * list can lose a field whose text is still kept.
 *
 * @returns `null` when the store could not be read. That is not an empty
 *   list: text may be kept there, so a caller must not say nothing is.
 */
export function readFieldDraftsUnder(
  key: string,
): { ids: string[]; text: string }[] | null {
  const under = `${PREFIX}${key}:`;
  const found: { ids: string[]; text: string }[] = [];
  try {
    const store = storage();
    if (store === null) return null;
    for (let i = 0; i < store.length; i++) {
      const name = store.key(i);
      if (name === null || !name.startsWith(under)) continue;
      found.push({
        ids: name.slice(under.length).split(":").map(decodeURIComponent),
        text: store.getItem(name) ?? "",
      });
    }
  } catch {
    return null;
  }
  return found;
}

/**
 * Keeps `text`; an empty field keeps nothing. Throws what the store throws,
 * so a caller can say the text is not being kept rather than lose it quietly.
 */
export function writeFieldDraft(key: string, text: string): void {
  const store = storage();
  if (text === "") {
    store?.removeItem(PREFIX + key);
    return;
  }
  if (store === null) throw new Error("this device has no local storage");
  store.setItem(PREFIX + key, text);
}

export function clearFieldDraft(key: string): void {
  try {
    storage()?.removeItem(PREFIX + key);
  } catch {
    // Nothing kept can be removed from a store that cannot be reached.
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
