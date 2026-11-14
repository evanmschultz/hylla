import type { DeviceDrafts } from "./deviceDrafts";

/**
 * Words the person wrote that leave a box by a choice of theirs, or by the
 * page, kept on this device as a box of their own until the person discards
 * them. Whatever drops words from a box sets them aside first, and does not
 * drop them when they cannot be set aside.
 *
 * Each aside is one box of the recovery store, `aside/<owner>/<id>`, with the
 * parts `text` and `from`. The owner is a card's id for a card's boxes
 * (`asideOwner`), so the card lists every aside of its own. A pairing's end
 * removes every box of the store, asides with them.
 *
 * The store is passed in, not read from `fieldDraft.ts`, which sets words
 * aside itself and so may not be imported from here.
 */

/** Every aside's box starts with this. */
export const ASIDE_PREFIX = "aside/";

/** Which path set the words aside. */
export type AsideFrom = "board-version" | "box-text" | "kept-before-typing";

export interface Aside {
  key: string;
  text: string;
  /** An `AsideFrom`; another word only if a later build wrote it. */
  from: string;
}

/** How many asides this page has made. */
let made = 0;

function ownerPrefix(owner: string): string {
  return `${ASIDE_PREFIX}${encodeURIComponent(owner)}/`;
}

function storeOf(drafts: DeviceDrafts | null): DeviceDrafts {
  if (drafts === null) {
    throw new Error("the recovery store is not installed for this page");
  }
  return drafts;
}

/**
 * The owner of the words of `box` (`fieldDraft.fieldPlace`): the card, for a
 * card's comment or answer box; the box itself for any other.
 */
export function asideOwner(box: string): string {
  const [surface, card] = box.split("/");
  if ((surface === "comment" || surface === "answer") && card) {
    return decodeURIComponent(card);
  }
  return box;
}

/**
 * Keeps `text` under `owner`. Blank text sets nothing aside.
 *
 * @returns the aside's key, or `null` when nothing was set aside
 * @throws when the store is paused or none is installed: nothing is kept
 *   then, and the caller must not drop the words
 */
export function setAside(
  drafts: DeviceDrafts | null,
  owner: string,
  text: string,
  from: AsideFrom,
): string | null {
  if (text.trim() === "") return null;
  // The time and this page's count first, so a listing by key is oldest
  // first; the random part keeps two pages' asides apart.
  made += 1;
  const id = [
    Date.now().toString().padStart(15, "0"),
    made.toString().padStart(9, "0"),
    crypto.randomUUID(),
  ].join("-");
  const key = `${ownerPrefix(owner)}${id}`;
  storeOf(drafts).update(key, () => ({ text, from }));
  return key;
}

/**
 * Keeps `text` under `owner` as `setAside` does, and answers once the store
 * has it on disk. Words count as set aside only then: until the store
 * answers, they are in this page alone, and a caller drops nothing before.
 *
 * @returns the aside's key, or `null` when the text is blank
 * @throws (rejects) when the store refuses or fails the write, or cannot
 *   take it at all; nothing the caller holds is dropped then
 */
export function setAsideKept(
  drafts: DeviceDrafts | null,
  owner: string,
  text: string,
  from: AsideFrom,
): Promise<string | null> {
  let key: string | null;
  try {
    key = setAside(drafts, owner, text, from);
  } catch (e) {
    return Promise.reject(e);
  }
  if (key === null) return Promise.resolve(null);
  const store = storeOf(drafts);
  const aside = key;
  return new Promise((resolve, reject) => {
    // Whether the store has answered for the aside; once it has, the promise
    // is settled.
    const answered = (): boolean => {
      const state = store.state(aside);
      if (state.kind === "kept") resolve(aside);
      else if (state.kind === "not-kept" || state.kind === "unreadable") {
        reject(new Error(state.why));
      } else if (state.kind === "saving") return false;
      // Nothing on its way for it: the store keeps no change now.
      else reject(new Error("your saved drafts are not being kept now"));
      return true;
    };
    if (answered()) return;
    const stop = store.subscribe(aside, () => {
      if (answered()) stop();
    });
  });
}

/**
 * Every aside of `owner`, oldest first.
 *
 * @returns `null` when the store cannot be read, which is not "none"
 */
export function asidesOf(
  drafts: DeviceDrafts | null,
  owner: string,
): Aside[] | null {
  const boxes = drafts?.under(ownerPrefix(owner)) ?? null;
  if (boxes === null) return null;
  return boxes
    .flatMap(({ key, body }) =>
      typeof body.text === "string" && body.text !== ""
        ? [
            {
              key,
              text: body.text,
              from: typeof body.from === "string" ? body.from : "",
            },
          ]
        : [],
    )
    .sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
}

/**
 * Removes the aside `key`, as the person asked.
 *
 * @throws as `setAside` does
 */
export function discardAside(drafts: DeviceDrafts | null, key: string): void {
  storeOf(drafts).update(key, () => undefined);
}
