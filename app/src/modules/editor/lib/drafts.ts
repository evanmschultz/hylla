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
    if (!enabled || !ready) return;
    const draft = readDraft(path, store);
    if (!draft) return;
    if (draft.content === diskRef.current) {
      clearDraft(path, store);
      return;
    }
    setOffer(draft);
  }, [enabled, ready, path, store]);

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
    toast.dismiss(NOTICE_ID);
    applyRef.current(draft.content);
  }, []);

  const discard = useCallback(() => {
    offerRef.current = null;
    setOffer(null);
    toast.dismiss(NOTICE_ID);
    clearDraft(pathRef.current, store);
  }, [store]);

  return { offer, note, restore, discard };
}

/**
 * A draft whose tab was not reopened after relaunch would otherwise sit
 * unseen; one notice at boot names every file still holding kept changes.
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
    const paths = listDraftPaths(
      storage === undefined ? defaultStorage() : storage,
    );
    if (paths.length === 0) return;
    const names = paths.map((p) => p.split(/[\\/]/).pop() ?? p);
    toast.warning("Unsaved edits kept", {
      id: NOTICE_ID,
      duration: NOTICE_MS,
      closeButton: true,
      description: names.join(", "),
      action: { label: "Open", onClick: () => openRef.current(paths[0]) },
    });
  }, [enabled, storage]);
}
