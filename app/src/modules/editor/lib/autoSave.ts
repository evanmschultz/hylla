import type { AutoSaveMode } from "@/modules/settings/autoSaveMode";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useCallback, useEffect, useMemo, useRef } from "react";

export type SavableEditor = {
  /** Dirty, or a write still in flight. */
  needsSave: () => boolean;
  save: () => Promise<boolean>;
};

export type AutoSaveTrigger = "focusChange" | "windowChange";

/** Leaving the window also leaves the editor, so focus mode saves on both. */
export function autoSaveFires(
  mode: AutoSaveMode,
  trigger: AutoSaveTrigger,
): boolean {
  if (trigger === "focusChange") return mode === "onFocusChange";
  return mode === "onFocusChange" || mode === "onWindowChange";
}

/**
 * Clean means nothing to do. Triggers that arrive while a save runs coalesce
 * into one follow-up, run only if the file still needs it: focus bouncing
 * must not write the same bytes twice, and an edit made mid-save must not be
 * left unsaved. The returned promise covers the follow-up and never rejects.
 */
export function createSingleFlightSave(
  editor: SavableEditor,
  onError: (e: unknown) => void = (e) => console.error("[autosave]", e),
): () => Promise<boolean> | null {
  let inFlight: Promise<boolean> | null = null;
  let again = false;
  const drain = async (): Promise<boolean> => {
    let saved = false;
    do {
      again = false;
      try {
        saved = await editor.save();
      } catch (e) {
        onError(e);
        saved = false;
      }
    } while (again && editor.needsSave());
    // Cleared in the same tick as the last check, so no trigger falls between.
    inFlight = null;
    return saved;
  };
  return () => {
    if (inFlight) {
      again = true;
      return null;
    }
    if (!editor.needsSave()) return null;
    inFlight = drain();
    return inFlight;
  };
}

/**
 * The window's `blur` also fires when focus enters an iframe (web preview,
 * PDF), which stays inside the app; `hasFocus` tells the two apart once the
 * focus move has settled.
 */
export function onWindowFocusLoss(cb: () => void): () => void {
  let timer: ReturnType<typeof setTimeout> | null = null;
  const onBlur = () => {
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(() => {
      timer = null;
      if (!document.hasFocus()) cb();
    }, 0);
  };
  window.addEventListener("blur", onBlur);
  return () => {
    window.removeEventListener("blur", onBlur);
    if (timer !== null) clearTimeout(timer);
  };
}

/** Wires the focus and window auto save modes for one editor. */
export function useFocusAutoSave(editor: SavableEditor, active: boolean) {
  const editorRef = useRef(editor);
  editorRef.current = editor;
  const saveOnce = useMemo(
    () =>
      createSingleFlightSave({
        needsSave: () => editorRef.current.needsSave(),
        save: () => editorRef.current.save(),
      }),
    [],
  );
  const trigger = useCallback(
    (kind: AutoSaveTrigger) => {
      const mode = usePreferencesStore.getState().editorAutoSaveMode;
      if (!autoSaveFires(mode, kind)) return;
      void saveOnce();
    },
    [saveOnce],
  );

  useEffect(() => onWindowFocusLoss(() => trigger("windowChange")), [trigger]);

  const wasActive = useRef(active);
  useEffect(() => {
    if (wasActive.current && !active) trigger("focusChange");
    wasActive.current = active;
  }, [active, trigger]);

  // A callback ref: the editor's root only mounts once the file has loaded.
  const detach = useRef<(() => void) | null>(null);
  const containerRef = useCallback(
    (el: HTMLElement | null) => {
      detach.current?.();
      detach.current = null;
      if (!el) return;
      const onFocusOut = (e: FocusEvent) => {
        const next = e.relatedTarget;
        if (next instanceof Node && el.contains(next)) return;
        trigger("focusChange");
      };
      el.addEventListener("focusout", onFocusOut);
      detach.current = () => el.removeEventListener("focusout", onFocusOut);
    },
    [trigger],
  );

  return { containerRef };
}
