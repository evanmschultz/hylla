import { usePreferencesStore } from "@/modules/settings/preferences";
import { useEffect, useRef } from "react";
import {
  matchBinding,
  SHORTCUTS,
  type ShortcutId,
  shortcutOnThisBuild,
} from "../shortcuts";
import { isRecordingShortcut } from "./recording";

export type ShortcutHandler = (e: KeyboardEvent) => void;
export type ShortcutHandlers = Partial<Record<ShortcutId, ShortcutHandler>>;

export type UseGlobalShortcutsOptions = {
  isDisabled?: (id: ShortcutId, e: KeyboardEvent) => boolean;
};

export function useGlobalShortcuts(
  handlers: ShortcutHandlers,
  options?: UseGlobalShortcutsOptions,
) {
  const latest = useRef({ handlers, options });
  latest.current = { handlers, options };

  // Access the shortcuts from the store
  const userShortcuts = usePreferencesStore((s) => s.shortcuts);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (isRecordingShortcut()) return;
      const { handlers, options } = latest.current;
      for (const s of SHORTCUTS) {
        // Before matching: the first match owns the key, so a shortcut this
        // build hides would silently eat a key the user gave a listed one.
        if (!shortcutOnThisBuild(s.id)) continue;
        if (e.repeat && !s.allowRepeat) continue;
        const bindings = userShortcuts[s.id] || s.defaultBindings;
        const isMatch = bindings.some((b) => matchBinding(e, b, s.id));
        if (!isMatch) continue;
        if (options?.isDisabled?.(s.id, e)) return;
        const h = handlers[s.id];
        if (!h) return;
        e.preventDefault();
        e.stopImmediatePropagation();
        h(e);
        return;
      }
    };
    window.addEventListener("keydown", onKey, { capture: true });
    return () =>
      window.removeEventListener("keydown", onKey, { capture: true });
  }, [userShortcuts]);
}
