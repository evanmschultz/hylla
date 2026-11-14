/**
 * What the phone keeps of the board for when the desktop cannot be reached.
 * The desktop is the only truth: this is the last board list that matched it,
 * shown labelled as saved until it matches again. Only the light list is kept,
 * never a thread's texts, a file's bytes, a graph or code; what is kept is
 * the owner's to declare (`offline.*` in `hylla-mobile.json`, seeded by the
 * phone shell). Each paired desktop's board is its own file, and forgetting
 * that desktop empties it.
 */

import type { BoardCopyStore } from "@/lib/boardReader";
import type { BoardCopy } from "@/lib/boardSync";
import { onPairingEnd } from "@/lib/remote/linkStatus";
import { LazyStore } from "@tauri-apps/plugin-store";
import { keptComputerFingerprints } from "./computerName";
import { phoneStore } from "./phoneStore";

export const KEY_BOARD_LIST = "offline.board_list";
export const KEY_OPENED_THREADS = "offline.opened_threads";
export const KEY_APPLETS = "offline.applets";

/** The paired desktop a saved board belongs to (`Paired` from `link_status`). */
export type BoardDesktop = { fingerprint: string };

/**
 * The file one paired desktop's saved board lives in, apart from the phone's
 * settings: one per desktop, named by its key's fingerprint, so a board
 * saved from one desktop is never shown as another's.
 */
export function boardCacheFile(desktop: BoardDesktop): string {
  const name = desktop.fingerprint.toLowerCase().replace(/[^a-z0-9]+/g, "-");
  if (name.replace(/-/g, "") === "") {
    throw new Error(
      `the paired desktop's fingerprint ${JSON.stringify(desktop.fingerprint)} names no file`,
    );
  }
  return `board-cache.${name}.json`;
}
/**
 * Where the copy sits in that file. Named for the shape of the cards it
 * holds: a card the desktop has not changed since is never sent again, so a
 * copy saved before cards carried their parent would show every sub-card
 * outside its parent for good, and one saved before cards listed the adds of
 * a recipient would show each old add as new the next time its card changed.
 * A copy under an older name is not read, and the next answer is the whole
 * board.
 */
const COPY_KEY = "board.with_adds";
/** Where copies of an older shape sit: dropped. */
const OLD_COPY_KEYS = ["board", "board.with_parents"];

/** What the owner declared the phone keeps; `ok: false` says why it cannot be read. */
export type OfflineDecl =
  | { ok: true; boardList: boolean }
  | { ok: false; problem: string };

/**
 * Reads the declaration. A value this build cannot honour is refused by
 * name, never treated as something else: keeping opened threads and keeping
 * applets each wait on the developer's ruling.
 */
export function readOfflineDecl(get: (key: string) => unknown): OfflineDecl {
  const boardList = get(KEY_BOARD_LIST);
  const threads = get(KEY_OPENED_THREADS);
  const applets = get(KEY_APPLETS);
  if (typeof boardList !== "boolean") {
    return {
      ok: false,
      problem: `${KEY_BOARD_LIST} is ${JSON.stringify(boardList)}; it must be true or false`,
    };
  }
  if (threads !== "none") {
    return {
      ok: false,
      problem: `${KEY_OPENED_THREADS} is ${JSON.stringify(threads)}; only "none" is built. Keeping opened threads on this device waits on the developer's ruling (board sync design, question 8).`,
    };
  }
  if (!Array.isArray(applets) || applets.length > 0) {
    return {
      ok: false,
      problem: `${KEY_APPLETS} is ${JSON.stringify(applets)}; only [] is built. Applets do not exist yet, and keeping them offline waits on the developer's ruling (board sync design, question 7).`,
    };
  }
  return { ok: true, boardList };
}

/**
 * The fingerprints of the computers a saved board file may exist for, kept in
 * the phone's own settings. A damaged pairing no longer names its computer,
 * so a sign-out finds the file by this list. Named on disk before the file is
 * first written, and let go only after it is emptied. The front end cannot
 * list this device's files, so a board an earlier build saved unlisted may
 * stay: a damaged sign-out always says so.
 */
export const KEY_SAVED_BOARDS = "saved_boards";

/**
 * The list's value is not a list of fingerprints. Only a sign-out resets it,
 * once it has said the list could not be read; until then no board is saved,
 * as a board saved past an unread list could outlive the next sign-out.
 */
class DamagedList extends Error {
  constructor() {
    super("its list of saved boards is damaged");
  }
}

/** The newest change to that list; the next one runs after it. */
let listTurn: Promise<unknown> = Promise.resolve();

function inListTurn<T>(change: (s: LazyStore) => Promise<T>): Promise<T> {
  const next = listTurn.catch(() => {}).then(() => change(phoneStore()));
  listTurn = next;
  return next;
}

/**
 * Whether the list in the store's memory may differ from its file: a change
 * was set and its save has not succeeded since. autoSave is off, so a retry
 * must save again even when memory already holds the entry.
 */
let listUnsaved = false;

/**
 * The list; empty when this phone has never listed a saved board. Throws what
 * the store throws, or a `DamagedList`.
 */
async function readSavedList(s: LazyStore): Promise<string[]> {
  const kept = await s.get<unknown>(KEY_SAVED_BOARDS);
  if (kept === undefined || kept === null) return [];
  if (!Array.isArray(kept) || !kept.every((f) => typeof f === "string")) {
    console.error(
      `hylla: ${KEY_SAVED_BOARDS} is ${JSON.stringify(kept)}; it must be a list of fingerprints`,
    );
    throw new DamagedList();
  }
  return kept;
}

async function saveList(s: LazyStore, list: string[]): Promise<void> {
  listUnsaved = true;
  await s.set(KEY_SAVED_BOARDS, list);
  await s.save();
  listUnsaved = false;
}

/**
 * Names `fingerprint` in the list. A list that cannot be read is left as it
 * is, and the throw fails the load or save that asked: writing it anew would
 * lose the names it holds.
 */
function listSaved(fingerprint: string): Promise<void> {
  return inListTurn(async (s) => {
    const list = await readSavedList(s);
    const listed = list.includes(fingerprint);
    if (listed && !listUnsaved) return;
    await saveList(s, listed ? list : [...list, fingerprint]);
  });
}

function unlistSaved(fingerprint: string): Promise<void> {
  return inListTurn(async (s) => {
    const list = await readSavedList(s);
    if (!list.includes(fingerprint) && !listUnsaved) return;
    await saveList(
      s,
      list.filter((f) => f !== fingerprint),
    );
  });
}

/** Also reads a native `{kind, message}` rejection. */
function why(e: unknown): string {
  if (
    typeof e === "object" &&
    e !== null &&
    "message" in e &&
    typeof e.message === "string"
  ) {
    return e.message;
  }
  return String(e);
}

const caches = new Map<string, LazyStore>();

/**
 * Counts the pairings that ended. A store made under an earlier count belongs
 * to a pairing that is gone, so it reads and writes nothing: the board's last
 * save as its screen closes comes after the forget.
 */
let pairingsEnded = 0;
onPairingEnd(() => {
  pairingsEnded += 1;
});

/** The newest write to each file; the next one runs after it. */
const writes = new Map<string, Promise<void>>();

/**
 * Runs `write` after every write to `desktop`'s file already on its way, so
 * a forget never lands before a save it was meant to undo.
 */
function inTurn(
  desktop: BoardDesktop,
  write: () => Promise<void>,
): Promise<void> {
  const file = boardCacheFile(desktop);
  const next = (writes.get(file) ?? Promise.resolve())
    .catch(() => {})
    .then(write);
  writes.set(file, next);
  const settled = () => {
    if (writes.get(file) === next) writes.delete(file);
  };
  next.then(settled, settled);
  return next;
}

function cacheStore(desktop: BoardDesktop): LazyStore {
  const file = boardCacheFile(desktop);
  let store = caches.get(file);
  if (store === undefined) {
    store = new LazyStore(file, { defaults: {}, autoSave: false });
    caches.set(file, store);
  }
  return store;
}

/** The phone's declared offline keeping, read from its own store. */
export async function loadOfflineDecl(): Promise<OfflineDecl> {
  try {
    const s = phoneStore();
    const [a, b, c] = await Promise.all(
      [KEY_BOARD_LIST, KEY_OPENED_THREADS, KEY_APPLETS].map((k) =>
        s.get<unknown>(k),
      ),
    );
    const read = new Map<string, unknown>([
      [KEY_BOARD_LIST, a],
      [KEY_OPENED_THREADS, b],
      [KEY_APPLETS, c],
    ]);
    return readOfflineDecl((k) => read.get(k));
  } catch (e) {
    return {
      ok: false,
      problem: `this device's settings could not be read: ${e instanceof Error ? e.message : String(e)}`,
    };
  }
}

/** The desktop whose board the app's reader keeps now, so a change of the owner's mind reaches it. */
let current: BoardDesktop | null = null;

/**
 * The declaration as it stands, or a throw naming why it cannot be read: the
 * reader says that on the board, so a missing saved board is never
 * unexplained.
 */
async function keepsBoardList(): Promise<boolean> {
  const decl = await loadOfflineDecl();
  if (!decl.ok) {
    throw new Error(`This device keeps no board while away: ${decl.problem}`);
  }
  return decl.boardList;
}

/**
 * The board copy store the phone's reader keeps `desktop`'s last matched copy
 * in; `null` for no paired desktop. The owner's declaration is read on every
 * load and save, so turning the board list off takes effect at once, and a
 * declaration that cannot be read fails the load or save with why.
 */
export function phoneBoardCopyStore(
  desktop: BoardDesktop | null,
): BoardCopyStore | null {
  current = desktop;
  if (desktop === null) return null;
  const pairing = pairingsEnded;
  const ended = () => pairing !== pairingsEnded;
  return {
    async load() {
      if (ended()) return null;
      // Listed before anything else, even when the board is declared off: an
      // earlier build may have saved a copy here, and its delete may fail.
      await listSaved(desktop.fingerprint);
      if (!(await keepsBoardList())) {
        // Declared off: what an earlier declaration kept goes too.
        await forgetSavedBoard(desktop);
        return null;
      }
      const s = cacheStore(desktop);
      for (const old of OLD_COPY_KEYS) {
        if (!(await s.has(old))) continue;
        await inTurn(desktop, async () => {
          await s.delete(old);
          await s.save();
        });
      }
      if (ended()) return null;
      const saved = await s.get<{
        copy: BoardCopy;
        savedAt: string;
      }>(COPY_KEY);
      return saved ?? null;
    },
    async save(copy, savedAt) {
      if (ended()) return;
      // Listed before anything else, as in `load`.
      await listSaved(desktop.fingerprint);
      if (!(await keepsBoardList())) {
        await forgetSavedBoard(desktop);
        return;
      }
      await inTurn(desktop, async () => {
        // Checked again in turn: the pairing may have ended while it waited.
        if (ended()) return;
        // Listed again in turn, as a forget queued first lets the entry go:
        // a file the list does not name could outlive a sign-out that cannot
        // name its computer. A list that cannot be saved keeps no copy, and
        // the save fails with why.
        await listSaved(desktop.fingerprint);
        if (ended()) return;
        const s = cacheStore(desktop);
        await s.set(COPY_KEY, { copy, savedAt });
        await s.save();
      });
    },
  };
}

/**
 * The owner's choice to keep the board list on this phone, saved to its own
 * settings. Turned off, the paired desktop's saved board is deleted now, not
 * at the next read, which may be a long way off with no link.
 */
export async function setKeepBoardList(keep: boolean): Promise<void> {
  const s = phoneStore();
  await s.set(KEY_BOARD_LIST, keep);
  // autoSave is off: an unsaved choice is lost at the next launch.
  await s.save();
  if (!keep && current !== null) await forgetSavedBoard(current);
}

/**
 * Deletes `desktop`'s saved board: on forgetting that desktop, or when the
 * owner declares the board list not kept.
 */
export async function forgetSavedBoard(desktop: BoardDesktop): Promise<void> {
  await inTurn(desktop, async () => {
    const s = cacheStore(desktop);
    await s.clear();
    await s.save();
    // In the same turn, so a save queued after this one lists the file again.
    // The file is empty now: a name left in the list holds none of the
    // board, and the next sign-out tries it again.
    await unlistSaved(desktop.fingerprint).catch((e: unknown) => {
      console.error(
        "hylla: the emptied saved board stays in the list of saved boards:",
        e,
      );
    });
  });
  // A desktop no longer paired keeps no handle here; pairing again opens anew.
  if (current?.fingerprint !== desktop.fingerprint) {
    caches.delete(boardCacheFile(desktop));
  }
}

/**
 * What a pairing's end left of the saved boards: `stays`, a board it could
 * not delete; `mayStay`, a board it could not find for certain. Each says
 * why, or is `null`.
 */
export type BoardsLeft = { stays: string | null; mayStay: string | null };

/**
 * Deletes every saved board this phone can name, at a pairing's end. A
 * damaged pairing (`desktop` null) does not name its computer, so the boards
 * are found by the list of saved boards and by the kept computer names, read
 * here before the sign-out deletes those names.
 */
export async function forgetBoards(
  desktop: BoardDesktop | null,
): Promise<BoardsLeft> {
  const named = desktop === null ? [] : [desktop.fingerprint];
  let unread: string | null = null;
  try {
    named.push(...(await keptComputerFingerprints()));
  } catch (e) {
    // The list of saved boards names any board this build saved; a name
    // matters only for an older one, and only with no computer to go by.
    if (desktop === null) unread = why(e);
  }
  return forgetEverySavedBoard(named, unread, desktop === null);
}

/**
 * Deletes every saved board this phone may hold, at a pairing's end: each
 * computer in `named`, and each the list of saved boards names. `unread` says
 * why a source of names could not be read, so a board may stay unnamed.
 * `unnamed` says no computer was named by the pairing: then a board an
 * earlier build saved unlisted, for a computer no name here finds, may stay,
 * and the front end cannot list the files to know.
 *
 * A damaged list is reset to empty here, after its reason is in the answer.
 */
export async function forgetEverySavedBoard(
  named: readonly string[],
  unread: string | null,
  unnamed = false,
): Promise<BoardsLeft> {
  const unreadable: string[] = [];
  if (unread !== null) unreadable.push(unread);
  let listed: string[] = [];
  let damaged = false;
  try {
    listed = await inListTurn(readSavedList);
  } catch (e) {
    damaged = e instanceof DamagedList;
    unreadable.push(why(e));
  }
  const files = new Map<string, BoardDesktop>();
  for (const fingerprint of [...named, ...listed]) {
    try {
      files.set(boardCacheFile({ fingerprint }), { fingerprint });
    } catch {
      // A fingerprint that names no file: no board was ever saved under it.
    }
  }
  const stays: string[] = [];
  for (const desktop of files.values()) {
    await forgetSavedBoard(desktop).catch((e: unknown) => {
      console.error("hylla: the saved board could not be deleted:", e);
      stays.push(why(e));
    });
  }
  const reasons: string[] = [];
  if (unnamed) {
    reasons.push(
      "Hylla cannot tell whether an earlier version saved a board here.",
    );
  }
  if (unreadable.length > 0) {
    reasons.push(
      `Hylla could not read which computers it saved boards for: ${unreadable.join(" ")}`,
    );
  }
  if (reasons.length > 0) {
    console.error("hylla: a saved board may stay:", reasons);
  }
  // Said in the answer already, so a failed reset is only logged: the next
  // sign-out reads the same damage and says it again.
  if (damaged) {
    await inListTurn((s) => saveList(s, [])).catch((e: unknown) => {
      console.error("hylla: the damaged list of saved boards stays:", e);
    });
  }
  return {
    stays:
      stays.length === 0 ? null : `It stays on this device. ${stays.join(" ")}`,
    mayStay:
      reasons.length === 0
        ? null
        : `It may stay on this device. ${reasons.join(" ")}`,
  };
}
