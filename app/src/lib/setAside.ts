import type { BoxBody, DeviceDrafts } from "./deviceDrafts";
import type { LinkRequest } from "./hylla";

/**
 * Words the person wrote that leave a box by a choice of theirs, or by the
 * page, kept on this device as a box of their own until the person discards
 * them. Whatever drops words from a box sets them aside first, and does not
 * drop them when they cannot be set aside.
 *
 * Each aside is one box of the recovery store, `aside/<owner>/<id>`, with the
 * parts `text` and `from`, and `to` and `links` when the dropped draft had
 * them, each written as a box's own copy writes it (`keptRecipients.ts`,
 * `keptLinks.ts`). The owner is a card's id for a card's boxes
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

/** Editor copies preserve deliberate blank text; board messages do not. */
export type AsideContent = "message" | "editor-copy";

/** A draft about to be dropped: its words, and whom and what it named. */
export interface Dropped {
  text: string;
  to?: readonly string[];
  links?: readonly LinkRequest[];
}

export interface Aside {
  key: string;
  /** May be blank for an editor copy or a message holding links. */
  text: string;
  /** An `AsideFrom`; another word only if a later build wrote it. */
  from: string;
  /** Absent when the draft named nobody. */
  to?: string[];
  /** Absent when the draft held no links. */
  links?: LinkRequest[];
}

/** The parts a dropped draft is kept as. */
function bodyOf(d: Dropped, from: AsideFrom): BoxBody {
  const to = d.to ?? [];
  const links = d.links ?? [];
  return {
    text: d.text,
    from,
    ...(to.length > 0 ? { to: JSON.stringify({ names: to, seen: null }) } : {}),
    ...(links.length > 0 ? { links: JSON.stringify(links) } : {}),
  };
}

/** The names of a kept `to` part: `{ names }`, or a bare list. */
function namesOf(raw: unknown): string[] {
  try {
    const v: unknown = typeof raw === "string" ? JSON.parse(raw) : null;
    const names = Array.isArray(v) ? v : (v as { names?: unknown })?.names;
    return Array.isArray(names) && names.every((n) => typeof n === "string")
      ? names
      : [];
  } catch {
    return [];
  }
}

/** The links of a kept `links` part. */
function linksOf(raw: unknown): LinkRequest[] {
  try {
    const v: unknown = typeof raw === "string" ? JSON.parse(raw) : null;
    return Array.isArray(v) &&
      v.every(
        (l) =>
          typeof l?.key === "string" && typeof l?.target?.kind === "string",
      )
      ? v
      : [];
  } catch {
    return [];
  }
}

/**
 * A box's kept draft as it is dropped: `text`, with the recipients and links
 * the box keeps beside it (`body`), which belong to that text.
 */
export function keptDraft(text: string, body: BoxBody | undefined): Dropped {
  const to = namesOf(body?.to);
  const links = linksOf(body?.links);
  return {
    text,
    ...(to.length > 0 ? { to } : {}),
    ...(links.length > 0 ? { links } : {}),
  };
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
 * Keeps `dropped` under `owner`: its text, or the whole draft. A draft with
 * neither words nor links sets nothing aside; recipients alone are no words.
 * Editor callers explicitly keep blank copies too; owner names do not opt in.
 *
 * @returns the aside's key, or `null` when nothing was set aside
 * @throws when the store is paused or none is installed: nothing is kept
 *   then, and the caller must not drop the words
 */
export function setAside(
  drafts: DeviceDrafts | null,
  owner: string,
  dropped: string | Dropped,
  from: AsideFrom,
  content: AsideContent = "message",
): string | null {
  const d = typeof dropped === "string" ? { text: dropped } : dropped;
  if (
    content === "message" &&
    d.text.trim() === "" &&
    (d.links?.length ?? 0) === 0
  )
    return null;
  // The time and this page's count first, so a listing by key is oldest
  // first; the random part keeps two pages' asides apart.
  made += 1;
  const id = [
    Date.now().toString().padStart(15, "0"),
    made.toString().padStart(9, "0"),
    crypto.randomUUID(),
  ].join("-");
  const key = `${ownerPrefix(owner)}${id}`;
  storeOf(drafts).update(key, () => bodyOf(d, from));
  return key;
}

/**
 * Keeps `dropped` under `owner` as `setAside` does, and answers once the
 * store has it on disk. Words count as set aside only then: until the store
 * answers, they are in this page alone, and a caller drops nothing before.
 * An aside the store refuses or fails is taken off the list again: the
 * caller keeps the words, so a second try leaves one copy, not two.
 *
 * @returns the aside's key, or `null` when nothing was set aside
 * @throws (rejects) when the store refuses or fails the write, or cannot
 *   take it at all; nothing the caller holds is dropped then
 */
export function setAsideKept(
  drafts: DeviceDrafts | null,
  owner: string,
  dropped: string | Dropped,
  from: AsideFrom,
  content: AsideContent = "message",
): Promise<string | null> {
  let key: string | null;
  try {
    key = setAside(drafts, owner, dropped, from, content);
  } catch (e) {
    return Promise.reject(e);
  }
  if (key === null) return Promise.resolve(null);
  const store = storeOf(drafts);
  const aside = key;
  return new Promise((resolve, reject) => {
    const fail = (why: string): void => {
      try {
        // Its key is new, so no earlier aside is removed with it. A box the
        // store cannot read stays paused, and the card lists none then.
        store.update(aside, () => undefined);
      } catch {
        // Said by the rejection below.
      }
      reject(new Error(why));
    };
    // Whether the store has answered for the aside; once it has, the promise
    // is settled.
    const answered = (): boolean => {
      const state = store.state(aside);
      if (state.kind === "kept") resolve(aside);
      else if (state.kind === "not-kept" || state.kind === "unreadable") {
        fail(state.why);
      } else if (state.kind === "saving") return false;
      // Nothing on its way for it: the store keeps no change now.
      else fail("your saved drafts are not being kept now");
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
  content: AsideContent = "message",
): Aside[] | null {
  const boxes = drafts?.under(ownerPrefix(owner)) ?? null;
  if (boxes === null) return null;
  return boxes
    .flatMap(({ key, body }): Aside[] => {
      const text = typeof body.text === "string" ? body.text : "";
      const to = namesOf(body.to);
      const links = linksOf(body.links);
      if (
        text === "" &&
        links.length === 0 &&
        !(content === "editor-copy" && typeof body.text === "string")
      )
        return [];
      return [
        {
          key,
          text,
          from: typeof body.from === "string" ? body.from : "",
          ...(to.length > 0 ? { to } : {}),
          ...(links.length > 0 ? { links } : {}),
        },
      ];
    })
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
