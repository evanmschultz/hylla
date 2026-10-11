import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

/**
 * iOS can kill a backgrounded app without any unload prompt, so a warning
 * cannot guard a dirty buffer on the phone. The buffer itself is kept on the
 * device until it is saved, reverted or explicitly discarded.
 */
const PREFIX = "hylla:editor-draft:";

/** Coalesces keystrokes; background/pagehide flushes immediately. */
export const DRAFT_FLUSH_MS = 400;

const NOTICE_ID = "editor-drafts";
/** The notice overlays the phone footer, where the Save button sits. */
const NOTICE_MS = 15_000;
/**
 * Each draft the person closed the boot notice over, as path → savedAt, so a
 * closed notice stays closed until that file keeps a newer edit. Outside
 * `PREFIX`, so it is never listed as a draft.
 */
const CLOSED_KEY = "hylla:editor-draft-notice-closed";

export type Draft = { content: string; savedAt: number };

function defaultStorage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

export function readDraft(
  path: string,
  storage: Storage | null = defaultStorage(),
): Draft | null {
  const raw = storage?.getItem(PREFIX + path);
  if (!raw) return null;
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

/** Throws on quota exhaustion so the caller can surface it, never swallow it. */
export function writeDraft(
  path: string,
  content: string,
  storage: Storage | null = defaultStorage(),
): void {
  if (!storage) throw new Error("no local storage for editor drafts");
  const draft: Draft = { content, savedAt: Date.now() };
  storage.setItem(PREFIX + path, JSON.stringify(draft));
}

export function clearDraft(
  path: string,
  storage: Storage | null = defaultStorage(),
): void {
  storage?.removeItem(PREFIX + path);
}

export function listDraftPaths(
  storage: Storage | null = defaultStorage(),
): string[] {
  if (!storage) return [];
  const out: string[] = [];
  for (let i = 0; i < storage.length; i++) {
    const key = storage.key(i);
    if (key?.startsWith(PREFIX)) out.push(key.slice(PREFIX.length));
  }
  return out.sort();
}

type DraftOptions = {
  enabled: boolean;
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
  storage?: Storage | null;
};

export type EditorDraft = {
  /** A kept draft awaiting the user's restore/discard choice. */
  offer: Draft | null;
  note: (content: string) => void;
  restore: () => void;
  discard: () => void;
};

/**
 * Why the browser's storage refused a draft, in words a reader can act on, or
 * "" when its error names no cause they could change.
 */
function notKeptReason(e: unknown): string {
  const name = e instanceof Error || e instanceof DOMException ? e.name : "";
  if (name === "QuotaExceededError") return "Storage is full.";
  if (name === "SecurityError") return "Storage is off.";
  return "";
}

export function useEditorDraft({
  enabled,
  path,
  ready,
  failed,
  diskContent,
  dirty,
  apply,
  storage,
}: DraftOptions): EditorDraft {
  const store = storage === undefined ? defaultStorage() : storage;
  const [offer, setOffer] = useState<Draft | null>(null);
  const offerRef = useRef<Draft | null>(null);
  offerRef.current = offer;
  const bufferRef = useRef<string | null>(null);
  const dirtyRef = useRef(dirty);
  dirtyRef.current = dirty;
  const diskRef = useRef(diskContent);
  diskRef.current = diskContent;
  const pathRef = useRef(path);
  pathRef.current = path;
  const applyRef = useRef(apply);
  applyRef.current = apply;
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const warnedRef = useRef(false);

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
      clearDraft(pathRef.current, store);
      return;
    }
    try {
      writeDraft(pathRef.current, buffer, store);
    } catch (e) {
      // The raw error is for a bug report; the notice says it in words.
      console.error("draft not kept:", e);
      if (!warnedRef.current) {
        warnedRef.current = true;
        const why = notKeptReason(e);
        toast.error("Edits not kept", {
          description: why
            ? `Save before leaving. ${why}`
            : "Save before leaving.",
        });
      }
    }
  }, [cancelTimer, enabled, store]);

  useEffect(() => {
    if (!enabled || !(ready || failed)) return;
    const draft = readDraft(path, store);
    // An offer made while the file could not be read ends once it reads
    // back as the draft's own text.
    if (draft && ready && draft.content === diskRef.current) {
      clearDraft(path, store);
      setOffer(null);
      return;
    }
    setOffer(draft);
  }, [enabled, ready, failed, path, store]);

  // Only after an edit this session: on load `dirty` is false before the
  // kept draft has been offered, and clearing then would lose it.
  useEffect(() => {
    if (!enabled || dirty || bufferRef.current === null || offerRef.current) {
      return;
    }
    cancelTimer();
    clearDraft(pathRef.current, store);
  }, [enabled, dirty, cancelTimer, store]);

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
  }, []);

  const discard = useCallback(() => {
    offerRef.current = null;
    setOffer(null);
    retireNotice();
    clearDraft(pathRef.current, store);
  }, [store]);

  return { offer, note, restore, discard };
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
 * unseen; one notice at boot names every file still holding kept changes.
 * Closing it is remembered per draft, so it stays closed until that file
 * keeps a newer edit, and the edits themselves stay kept.
 */
export function useDraftNotice(
  enabled: boolean,
  openFile: (path: string) => void,
  storage?: Storage | null,
): void {
  const openRef = useRef(openFile);
  openRef.current = openFile;
  useEffect(() => {
    if (!enabled) return;
    const store = storage === undefined ? defaultStorage() : storage;
    const kept = listDraftPaths(store).flatMap((path) => {
      const draft = readDraft(path, store);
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
  }, [enabled, storage]);
}
