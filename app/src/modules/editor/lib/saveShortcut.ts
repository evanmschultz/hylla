import { IS_MAC } from "@/lib/platform";
import { useGlobalShortcuts } from "@/modules/shortcuts";

export type SaveTarget = { save: () => Promise<boolean> };

/**
 * The one save entry point for the shortcut and the command palette. Ungated:
 * `save` already treats a clean file as done, and a dirty gate would skip the
 * save owed after an in-flight write. No editor is a quiet no-op; the caller
 * still consumes the key.
 */
export function saveActiveEditor(
  editor: SaveTarget | null | undefined,
): Promise<boolean> | null {
  if (!editor) return null;
  return editor.save().catch((e) => {
    console.error("[save]", e);
    return false;
  });
}

/**
 * Off macOS the save chord is Ctrl+S, which a shell program owns (XOFF,
 * nano, emacs, readline search), so a focused terminal keeps it. macOS
 * terminals leave Cmd chords to the app.
 */
export function saveShortcutYieldsToTerminal(
  target: EventTarget | null,
  isMac: boolean,
): boolean {
  if (isMac) return false;
  return target instanceof Element && target.closest(".xterm") !== null;
}

/** The `editor.save` shortcut, kept whole here so its wiring is testable. */
export function useSaveShortcut(
  getActiveEditor: () => SaveTarget | null | undefined,
  isMac: boolean = IS_MAC,
) {
  useGlobalShortcuts(
    {
      "editor.save": () => {
        void saveActiveEditor(getActiveEditor());
      },
    },
    {
      isDisabled: (id, e) =>
        id === "editor.save" && saveShortcutYieldsToTerminal(e.target, isMac),
    },
  );
}
