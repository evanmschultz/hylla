import {
  deviceDrafts,
  EDITOR_BOX_PREFIX,
  EDITOR_DRAFT_PART,
  installedDeviceDrafts,
} from "@/lib/fieldDraft";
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
const liveFlushers = new Set<() => void>();

/**
 * Keeps a recovery copy of every open file with unsaved changes now, without
 * waiting for the keystroke pause. The store's own drain says when the copies
 * are on disk (`flushDrafts` in `lib/flushDrafts.ts`).
 */
export function flushEditorDrafts(): void {
  for (const flush of [...liveFlushers]) flush();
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
  const boxes = installedDeviceDrafts()?.under(EDITOR_BOX_PREFIX);
  if (boxes === null || boxes === undefined) return null;
  return boxes.map((b) => b.key.slice(EDITOR_BOX_PREFIX.length)).sort();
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

  const flush = useCallback(() => {
    cancelTimer();
    // While an older draft awaits a choice, overwriting it would lose it.
    if (!enabled || offerRef.current) return;
    const buffer = bufferRef.current;
    if (buffer === null) return;
    if (!dirtyRef.current) {
      clearDraft(pathRef.current);
      return;
    }
    try {
      writeDraft(pathRef.current, buffer, baseRef.current);
    } catch (e) {
      warnNotKept(e);
    }
  }, [cancelTimer, enabled, warnNotKept]);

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
    // Edits typed while the store was shut are kept now, unless older ones
    // wait for the person's choice; they are written only after it.
    if (draft === null) flush();
  }, [enabled, open, ready, failed, path, flush]);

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
      if (document.visibilityState === "hidden") flush();
    };
    document.addEventListener("visibilitychange", onHidden);
    window.addEventListener("pagehide", flush);
    return () => {
      document.removeEventListener("visibilitychange", onHidden);
      window.removeEventListener("pagehide", flush);
      cancelTimer();
    };
  }, [enabled, flush, cancelTimer]);

  const note = useCallback(
    (content: string) => {
      if (!enabled) return;
      bufferRef.current = content;
      cancelTimer();
      timerRef.current = setTimeout(flush, DRAFT_FLUSH_MS);
    },
    [enabled, cancelTimer, flush],
  );

  const restore = useCallback(() => {
    const draft = offerRef.current;
    if (!draft) return;
    offerRef.current = null;
    setOffer(null);
    retireNotice();
    applyRef.current(draft.content);
    unreportedRef.current = true;
    dirtyRef.current = true;
  }, []);

  const discard = useCallback(() => {
    offerRef.current = null;
    setOffer(null);
    retireNotice();
    // Edits typed while the offer waited take the older ones' place.
    if (bufferRef.current === null) clearDraft(pathRef.current);
    else flush();
  }, [flush]);

  // A draft on its way back into the file is no question to show.
  // `dirty`, not the noted buffer: typing undone or saved is not at stake.
  return {
    offer: restoring ? null : offer,
    typedSince: !restoring && offer !== null && dirty,
    note,
    restore,
    discard,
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

function readClosed(storage: Storage | null): Record<string, number> {
  const raw = storage?.getItem(CLOSED_KEY);
  if (!raw) return {};
  try {
    const parsed: unknown = JSON.parse(raw);
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      return Object.fromEntries(
        Object.entries(parsed).filter(([, at]) => typeof at === "number"),
      );
    }
  } catch {
    // An unreadable record silences nothing: the notice shows again.
  }
  return {};
}

function writeClosed(
  storage: Storage | null,
  closed: Record<string, number>,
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
      return draft ? [{ path, savedAt: draft.savedAt }] : [];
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
