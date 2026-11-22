import {
  deviceDrafts,
  EDITOR_BOX_PREFIX,
  EDITOR_DRAFT_PART,
  installedDeviceDrafts,
} from "@/lib/fieldDraft";
import {
  ASIDE_PREFIX,
  type Aside,
  asidesOf,
  discardAside,
  setAsideKept,
} from "@/lib/setAside";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { toast } from "sonner";

/**
 * A quit, an update and iOS ending a backgrounded app all end the page
 * without asking, so no warning guards a dirty buffer. The buffer itself is
 * kept on the device as a recovery copy until it is saved, reverted or
 * explicitly discarded; the file on disk is never written from it.
 *
 * Kept in Hylla's recovery store (`lib/deviceDrafts.ts`), one box per file,
 * like every other unsent text on this device: a write there is on disk once
 * the store answers, and a quit waits for it. Edits an older build kept in the
 * web view's storage are moved into the same boxes as the store opens
 * (`olderDrafts` in `lib/fieldDraft.ts`).
 */

/** Coalesces keystrokes; a quit, an update, background and pagehide flush at once. */
export const DRAFT_FLUSH_MS = 400;

/** The flush of every open editor's buffer. */
const liveFlushers = new Set<() => Promise<void>>();
// Started writes outlive their editor; a quit must still wait for them.
const pendingWrites = new Set<Promise<void>>();

/**
 * Keeps a recovery copy of every open file with unsaved changes now, without
 * waiting for the keystroke pause. The store's own drain says when the copies
 * are on disk (`flushDrafts` in `lib/flushDrafts.ts`).
 */
export async function flushEditorDrafts(): Promise<void> {
  const started = [...liveFlushers].map((flush) => flush());
  const results = await Promise.allSettled([...started, ...pendingWrites]);
  const errors = results.flatMap((r) =>
    r.status === "rejected" ? [r.reason] : [],
  );
  if (errors.length)
    throw new Error(
      `Editor drafts could not be kept: ${errors.map(String).join("; ")}`,
    );
}

/** Recovery choices contain words, not an invented disk base or save date. */
export type EditorAside = Aside;

export function listEditorAsides(path: string): EditorAside[] | null {
  return asidesOf(installedDeviceDrafts(), boxOf(path), "editor-copy");
}

const NOTICE_ID = "editor-drafts";
/** The notice overlays the phone footer, where the Save button sits. */
const NOTICE_MS = 15_000;
/**
 * Each draft the person closed the boot notice over, as path → savedAt, so a
 * closed notice stays closed until that file keeps a newer edit. It holds no
 * typed words, so it stays in the web view's storage.
 */
const CLOSED_KEY = "hylla:editor-draft-notice-closed";

export type Draft = {
  content: string;
  savedAt: number;
  /**
   * Names the disk text the edits were made on (`baseOf`). A copy without
   * one, or whose file has changed on disk since, is never put back unasked.
   */
  base?: string;
};

/**
 * Names a disk text by its length and FNV-1a 32 over its UTF-16 units:
 * enough to tell a file changed since a copy was kept, synchronous, and
 * cheap on a large file.
 */
export function baseOf(disk: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < disk.length; i++) {
    hash = Math.imul(hash ^ disk.charCodeAt(i), 0x01000193);
  }
  return `${disk.length}:${(hash >>> 0).toString(16)}`;
}

function webStorage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

/** The box that keeps the edits to `path`. */
function boxOf(path: string): string {
  return EDITOR_BOX_PREFIX + path;
}

/** The kept edits to `path`, or `null` when none are kept or can be read yet. */
export function readDraft(path: string): Draft | null {
  const raw = installedDeviceDrafts()?.read(boxOf(path))?.[EDITOR_DRAFT_PART];
  if (typeof raw !== "string" || raw === "") return null;
  try {
    const parsed: unknown = JSON.parse(raw);
    if (
      parsed &&
      typeof parsed === "object" &&
      typeof (parsed as Draft).content === "string" &&
      typeof (parsed as Draft).savedAt === "number"
    ) {
      return parsed as Draft;
    }
  } catch {
    // Unparseable entry falls through to null: it cannot be restored anyway.
  }
  return null;
}

/**
 * Keeps `content` as the edits to `path`, made on the disk text `base`
 * names. Throws when the store is not installed or the box is paused, so the
 * caller can say the edits are not being kept; a write the store later
 * refuses is said by the box's state.
 */
export function writeDraft(path: string, content: string, base?: string): void {
  const draft: Draft = { content, savedAt: Date.now(), base };
  deviceDrafts().update(boxOf(path), () => ({
    [EDITOR_DRAFT_PART]: JSON.stringify(draft),
  }));
}

/** Drops the kept edits to `path`; a file with none kept writes nothing. */
export function clearDraft(path: string): void {
  const drafts = installedDeviceDrafts();
  if (drafts === null || drafts.read(boxOf(path)) === undefined) return;
  try {
    drafts.update(boxOf(path), () => undefined);
  } catch (e) {
    // A paused box keeps its edits; they are offered again on the next launch.
    console.error("draft not cleared:", e);
  }
}

/**
 * Every file with kept edits, or `null` while the store cannot say: still
 * opening, or holding a box it cannot read.
 */
export function listDraftPaths(): string[] | null {
  const store = installedDeviceDrafts();
  const boxes = store?.under(EDITOR_BOX_PREFIX);
  const prefix = ASIDE_PREFIX + encodeURIComponent(EDITOR_BOX_PREFIX);
  const asides = store?.under(prefix);
  if (boxes == null || asides == null) return null;
  const paths = new Set(
    boxes.map((b) => b.key.slice(EDITOR_BOX_PREFIX.length)),
  );
  for (const aside of asides) {
    const owner = aside.key.slice(ASIDE_PREFIX.length).split("/")[0];
    try {
      const box = decodeURIComponent(owner);
      if (
        box.startsWith(EDITOR_BOX_PREFIX) &&
        asidesOf(store, box, "editor-copy")?.length
      ) {
        paths.add(box.slice(EDITOR_BOX_PREFIX.length));
      }
    } catch {
      // A malformed owner cannot name a file to open.
    }
  }
  return [...paths].sort();
}

/**
 * Whether the store has opened, so a kept draft can be offered; re-rendered
 * when its load ends, since the phone asks before the store has opened.
 */
function useDraftsOpen(enabled: boolean): boolean {
  const subscribe = useCallback(
    (onChange: () => void) => {
      const drafts = enabled ? installedDeviceDrafts() : null;
      if (drafts === null) return () => {};
      const off = drafts.subscribeAll(onChange);
      return () => {
        off();
      };
    },
    [enabled],
  );
  return useSyncExternalStore(
    subscribe,
    () => enabled && installedDeviceDrafts()?.loadStatus() === "loaded",
  );
}

type DraftOptions = {
  enabled: boolean;
  /**
   * Puts a kept draft back into a file that reads, as unsaved changes, with
   * no question, when the file is still the text the draft was made on and
   * nothing was typed first. A file that changed on disk since, or that
   * cannot be read, still offers its draft.
   */
  auto?: boolean;
  /** The editor can take `apply` now; an automatic restore waits for it. */
  canApply?: boolean;
  path: string;
  /** The buffer has loaded from disk; before that there is nothing to guard. */
  ready: boolean;
  /**
   * The file could not be read, as when it is gone: a kept draft is offered
   * anyway, with no disk text to restore it into.
   */
  failed: boolean;
  /** Disk text as loaded; a draft equal to it carries nothing to restore. */
  diskContent: string | null;
  dirty: boolean;
  /** Replaces the whole buffer; must route through the editor's change path. */
  apply: (content: string) => void;
};

export type EditorDraft = {
  /** A kept draft awaiting the user's restore/discard choice. */
  offer: Draft | null;
  /**
   * The offer waits over unsaved typing: Restore would replace it, and it is
   * not kept on the device until the person picks.
   */
  typedSince: boolean;
  note: (content: string) => void;
  restore: () => void;
  discard: () => void;
  asides: EditorAside[] | null;
  restoreAside: (key: string) => Promise<void>;
  discardAside: (key: string) => Promise<void>;
};

export function useEditorDraft({
  enabled,
  auto = false,
  canApply = true,
  path,
  ready,
  failed,
  diskContent,
  dirty,
  apply,
}: DraftOptions): EditorDraft {
  const open = useDraftsOpen(enabled);
  const [offer, setOffer] = useState<Draft | null>(null);
  const offerRef = useRef<Draft | null>(null);
  offerRef.current = offer;
  // The buffer already held this session's typing when the draft was found:
  // putting the draft back unasked would replace it.
  const [typedFirst, setTypedFirst] = useState(false);
  const bufferRef = useRef<string | null>(null);
  // Kept text was put into the buffer and the editor has not yet said the
  // file is unsaved: a quit in that gap must keep the copy, not drop it.
  const unreportedRef = useRef(false);
  if (dirty) unreportedRef.current = false;
  const dirtyRef = useRef(dirty);
  dirtyRef.current = dirty || unreportedRef.current;
  const diskRef = useRef(diskContent);
  diskRef.current = diskContent;
  const diskBase = useMemo(
    () => (diskContent === null ? undefined : baseOf(diskContent)),
    [diskContent],
  );
  const baseRef = useRef(diskBase);
  baseRef.current = diskBase;
  const pathRef = useRef(path);
  pathRef.current = path;
  const applyRef = useRef(apply);
  applyRef.current = apply;
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const warnedRef = useRef(false);

  const warnNotKept = useCallback((e: unknown) => {
    // The raw error is for a bug report; the notice says what to do.
    console.error("draft not kept:", e);
    if (warnedRef.current) return;
    warnedRef.current = true;
    toast.error("Edits not kept", { description: "Save before leaving." });
  }, []);

  const cancelTimer = useCallback(() => {
    if (timerRef.current !== null) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const identity = useMemo(
    () => ({
      path,
      store: installedDeviceDrafts(),
      enabled,
      buffer: null as string | null,
      dirty: false,
      base: undefined as string | undefined,
      offer: null as Draft | null,
      preserved: null as Draft | null,
    }),
    [path, enabled],
  );
  const identityRef = useRef(identity);
  if (
    identityRef.current.path !== path ||
    identityRef.current.enabled !== enabled
  ) {
    bufferRef.current = null;
    offerRef.current = null;
    unreportedRef.current = false;
  }
  identityRef.current = identity;
  identity.buffer = bufferRef.current;
  identity.dirty = dirtyRef.current;
  identity.base = baseRef.current;
  identity.offer = offerRef.current;
  const mountedRef = useRef(true);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);
  const pendingRef = useRef<Promise<void> | null>(null);
  const preservedRef = useRef<{ draft: Draft; key: string } | null>(null);
  const enqueue = useCallback(
    (
      work: (check: () => void) => void | Promise<void>,
      persistenceOnly = false,
    ) => {
      const session = identityRef.current;
      const check = () => {
        if (
          !mountedRef.current ||
          identityRef.current !== session ||
          installedDeviceDrafts() !== session.store
        ) {
          throw new Error("The editor recovery session changed");
        }
      };
      const run = () => {
        if (!persistenceOnly) check();
        return work(check);
      };
      let result: void | Promise<void>;
      try {
        result = pendingRef.current
          ? pendingRef.current.catch(() => {}).then(run)
          : run();
      } catch (error) {
        warnNotKept(error);
        return Promise.reject(error);
      }
      if (!result) return Promise.resolve();
      const next = result.finally(() => {
        if (pendingRef.current === next) pendingRef.current = null;
        pendingWrites.delete(next);
      });
      pendingWrites.add(next);
      pendingRef.current = next;
      return next;
    },
    [warnNotKept],
  );
  const [asides, setAsides] = useState<EditorAside[] | null>(null);
  useEffect(() => {
    if (!enabled) return;
    const store = installedDeviceDrafts();
    const refresh = () => setAsides(listEditorAsides(path));
    refresh();
    return store?.subscribeAll(refresh);
  }, [enabled, path]);

  const flush = useCallback(() => {
    cancelTimer();
    const session = identityRef.current;
    if (session.store !== installedDeviceDrafts()) {
      return Promise.reject(
        new Error(
          "The editor recovery store changed; reopen this file before leaving",
        ),
      );
    }
    session.buffer = bufferRef.current;
    session.dirty = dirtyRef.current;
    session.base = baseRef.current;
    session.offer = offerRef.current;
    if (preservedRef.current?.draft === session.offer)
      session.preserved = session.offer;
    return enqueue(() => {
      if (!session.enabled || session.buffer === null) return;
      const store = session.store;
      if (!store) throw new Error("The editor recovery store is unavailable");
      const box = boxOf(session.path);
      const write = () => {
        if (session.buffer === null) return;
        if (!session.dirty) {
          if (store.read(box) !== undefined) store.update(box, () => undefined);
        } else {
          const draft: Draft = {
            content: session.buffer,
            savedAt: Date.now(),
            base: session.base,
          };
          store.update(box, () => ({
            [EDITOR_DRAFT_PART]: JSON.stringify(draft),
          }));
        }
        return store.flush().then((left) => {
          // The shared drain names current-store failures by file. A detached
          // store is not in that drain, so its failure must travel with this write.
          if (left.includes(box) && installedDeviceDrafts() !== store) {
            throw new Error(
              "The editor draft could not be kept in its original store",
            );
          }
        });
      };
      const draft = session.offer;
      if (draft === null || session.preserved === draft) return write();
      return setAsideKept(
        store,
        box,
        draft.content,
        "kept-before-typing",
        "editor-copy",
      ).then((key) => {
        if (key === null)
          throw new Error("The older editor draft was not set aside");
        session.preserved = draft;
        if (identityRef.current === session)
          preservedRef.current = { draft, key };
        return write();
      });
    }, true);
  }, [cancelTimer, enqueue]);
  const flushQuietly = useCallback(() => {
    void flush().catch(warnNotKept);
  }, [flush, warnNotKept]);

  useEffect(() => {
    if (!enabled) return;
    liveFlushers.add(flush);
    return () => {
      liveFlushers.delete(flush);
    };
  }, [enabled, flush]);

  // A write the store refused or could not make is said, as a refused one is.
  // A store that never opened is said once for the whole page, with its way
  // to try again (`lib/fieldDraft.ts`), so it is not said here too.
  useEffect(() => {
    const drafts = enabled ? installedDeviceDrafts() : null;
    if (drafts === null) return;
    const box = boxOf(path);
    const off = drafts.subscribe(box, () => {
      if (drafts.loadFailure() !== null) return;
      const state = drafts.state(box);
      if (state.kind === "not-kept" || state.kind === "unreadable") {
        warnNotKept(new Error(state.why));
      }
    });
    return () => {
      off();
    };
  }, [enabled, path, warnNotKept]);

  useEffect(() => {
    if (!enabled || !open || !(ready || failed)) return;
    let draft = readDraft(path);
    // An offer made while the file could not be read ends once it reads
    // back as the draft's own text.
    if (draft && ready && draft.content === diskRef.current) {
      clearDraft(path);
      draft = null;
    }
    setTypedFirst(bufferRef.current !== null);
    offerRef.current = draft;
    setOffer(draft);
    // Keep new typing without losing the older recovery choice.
    flushQuietly();
  }, [enabled, open, ready, failed, path, flushQuietly]);

  // The kept text goes back as unsaved changes and stays kept: only a save or
  // a revert drops it. The boot notice stays up for the other files it names.
  // Unasked only into the text it was made on: a file another program changed
  // since must not be written over by an auto save nobody chose.
  const restoring =
    auto &&
    ready &&
    !typedFirst &&
    offer !== null &&
    offer.base !== undefined &&
    offer.base === diskBase;
  useEffect(() => {
    if (!restoring || !canApply || offer === null) return;
    offerRef.current = null;
    setOffer(null);
    applyRef.current(offer.content);
    unreportedRef.current = true;
    dirtyRef.current = true;
  }, [restoring, canApply, offer]);

  // Only after an edit this session: on load `dirty` is false before the
  // kept draft has been offered, and clearing then would lose it.
  useEffect(() => {
    if (!enabled || dirty || bufferRef.current === null || offerRef.current) {
      return;
    }
    cancelTimer();
    clearDraft(pathRef.current);
  }, [enabled, dirty, cancelTimer]);

  useEffect(() => {
    if (!enabled) return;
    const onHidden = () => {
      if (document.visibilityState === "hidden") flushQuietly();
    };
    document.addEventListener("visibilitychange", onHidden);
    window.addEventListener("pagehide", flushQuietly);
    return () => {
      document.removeEventListener("visibilitychange", onHidden);
      window.removeEventListener("pagehide", flushQuietly);
      cancelTimer();
    };
  }, [enabled, flushQuietly, cancelTimer]);

  const note = useCallback(
    (content: string) => {
      if (!enabled) return;
      bufferRef.current = content;
      identityRef.current.buffer = content;
      cancelTimer();
      timerRef.current = setTimeout(flushQuietly, DRAFT_FLUSH_MS);
    },
    [enabled, cancelTimer, flushQuietly],
  );

  const preserveTyping = useCallback(function keep(
    check: () => void,
    replace: () => void,
    kept: string | null = null,
  ): void | Promise<void> {
    check();
    const current = bufferRef.current;
    if (!dirtyRef.current || current === null || current === kept) {
      return replace();
    }
    return setAsideKept(
      deviceDrafts(),
      boxOf(pathRef.current),
      current,
      "box-text",
      "editor-copy",
    ).then((key) => {
      check();
      if (key === null)
        throw new Error("Current editor text was not set aside");
      return keep(check, replace, current);
    });
  }, []);

  const restore = useCallback(() => {
    void enqueue((check) => {
      const draft = offerRef.current;
      if (!draft) return;
      return preserveTyping(check, () => {
        writeDraft(pathRef.current, draft.content, draft.base);
        offerRef.current = null;
        setOffer(null);
        retireNotice();
        bufferRef.current = draft.content;
        unreportedRef.current = true;
        dirtyRef.current = true;
        applyRef.current(draft.content);
      });
    }).catch(warnNotKept);
  }, [enqueue, preserveTyping, warnNotKept]);

  const discard = useCallback(() => {
    void enqueue(() => {
      offerRef.current = null;
      setOffer(null);
      retireNotice();
      if (bufferRef.current === null || !dirtyRef.current)
        clearDraft(pathRef.current);
      else writeDraft(pathRef.current, bufferRef.current, baseRef.current);
    }).catch(warnNotKept);
  }, [enqueue, warnNotKept]);

  const restoreAside = useCallback(
    (key: string) =>
      enqueue(async (check) => {
        const store = deviceDrafts();
        const box = boxOf(pathRef.current);
        const selected = asidesOf(store, box, "editor-copy")?.find(
          (aside) => aside.key === key,
        );
        if (!selected)
          throw new Error("This editor recovery copy is unavailable");
        const draft = offerRef.current;
        if (draft !== null && preservedRef.current?.draft !== draft) {
          const saved = await setAsideKept(
            store,
            box,
            draft.content,
            "kept-before-typing",
            "editor-copy",
          );
          check();
          if (saved === null)
            throw new Error("The older editor draft was not set aside");
          preservedRef.current = { draft, key: saved };
        }
        await preserveTyping(check, () => {
          // Asides have no disk base; do not invent one for automatic restore.
          writeDraft(pathRef.current, selected.text);
          offerRef.current = null;
          setOffer(null);
          bufferRef.current = selected.text;
          unreportedRef.current = true;
          dirtyRef.current = true;
          applyRef.current(selected.text);
        });
        const left = await store.flush();
        if (left.includes(box))
          throw new Error("The restored editor draft could not be kept");
      }),
    [enqueue, preserveTyping],
  );

  const discardEditorAside = useCallback(
    (key: string) =>
      enqueue(async () => {
        if (
          !listEditorAsides(pathRef.current)?.some((aside) => aside.key === key)
        ) {
          throw new Error("This editor recovery copy is unavailable");
        }
        discardAside(deviceDrafts(), key);
        const left = await deviceDrafts().flush();
        if (left.includes(key))
          throw new Error("The editor recovery copy could not be discarded");
      }),
    [enqueue],
  );

  // A draft on its way back into the file is no question to show.
  // `dirty`, not the noted buffer: typing undone or saved is not at stake.
  return {
    offer: restoring ? null : offer,
    typedSince: !restoring && offer !== null && dirty,
    note,
    restore,
    discard,
    asides,
    restoreAside,
    discardAside: discardEditorAside,
  };
}

/**
 * The boot notice on screen. Sonner reports a close by hand and a dismiss by
 * code through one callback; only the first may silence the notice for the
 * files it names, so answering one file's draft marks it retired first.
 */
let shownNotice: { retired: boolean } | null = null;

function retireNotice(): void {
  if (shownNotice) shownNotice.retired = true;
  toast.dismiss(NOTICE_ID);
}

function readClosed(storage: Storage | null): Record<string, number | string> {
  const raw = storage?.getItem(CLOSED_KEY);
  if (!raw) return {};
  try {
    const parsed: unknown = JSON.parse(raw);
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      return Object.fromEntries(
        Object.entries(parsed).filter(
          ([, at]) => typeof at === "number" || typeof at === "string",
        ),
      );
    }
  } catch {
    // An unreadable record silences nothing: the notice shows again.
  }
  return {};
}

function writeClosed(
  storage: Storage | null,
  closed: Record<string, number | string>,
): void {
  if (!storage) return;
  try {
    if (Object.keys(closed).length === 0) storage.removeItem(CLOSED_KEY);
    else storage.setItem(CLOSED_KEY, JSON.stringify(closed));
  } catch (e) {
    // Unrecorded, the closed notice only shows again at the next launch.
    console.error("draft notice close not kept:", e);
  }
}

/**
 * A draft whose tab was not reopened after relaunch would otherwise sit
 * unseen; one notice at boot, once the store has opened, names every file
 * still holding kept changes. Closing it is remembered per draft, so it stays
 * closed until that file keeps a newer edit, and the edits themselves stay
 * kept.
 */
export function useDraftNotice(
  enabled: boolean,
  openFile: (path: string) => void,
): void {
  const openRef = useRef(openFile);
  openRef.current = openFile;
  const open = useDraftsOpen(enabled);
  useEffect(() => {
    if (!enabled || !open) return;
    const store = webStorage();
    const kept = (listDraftPaths() ?? []).flatMap((path) => {
      const draft = readDraft(path);
      const asides = listEditorAsides(path) ?? [];
      const savedAt = asides.length
        ? JSON.stringify([
            draft?.savedAt ?? null,
            asides.map((aside) => aside.key),
          ])
        : draft?.savedAt;
      return savedAt === undefined ? [] : [{ path, savedAt }];
    });
    const closed = readClosed(store);
    // A record outlives neither its draft nor a newer edit to it.
    const stillClosed = Object.fromEntries(
      kept
        .filter((d) => closed[d.path] === d.savedAt)
        .map((d) => [d.path, d.savedAt]),
    );
    if (Object.keys(stillClosed).length !== Object.keys(closed).length) {
      writeClosed(store, stillClosed);
    }
    const unseen = kept.filter((d) => !(d.path in stillClosed));
    if (unseen.length === 0) return;
    const names = unseen.map((d) => d.path.split(/[\\/]/).pop() ?? d.path);
    const handle = { retired: false };
    shownNotice = handle;
    toast.warning("Unsaved edits kept", {
      id: NOTICE_ID,
      duration: NOTICE_MS,
      closeButton: true,
      description: names.join(", "),
      action: {
        label: "Open",
        onClick: () => openRef.current(unseen[0].path),
      },
      onDismiss: () => {
        if (shownNotice === handle) shownNotice = null;
        if (handle.retired) return;
        const now = readClosed(store);
        for (const d of unseen) now[d.path] = d.savedAt;
        writeClosed(store, now);
      },
    });
  }, [enabled, open]);
}
