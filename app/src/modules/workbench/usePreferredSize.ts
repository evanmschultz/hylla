import { useCallback, useState } from "react";
import { saveUiSize, uiSize } from "./store";

/**
 * A size the user chose for one panel or box, by name, remembered in the
 * `ui.workbench` row beside the sidebar widths. `null` until the user has
 * chosen one, so the caller's own default applies.
 */
export function usePreferredSize(
  key: string,
): [number | null, (px: number) => void] {
  const [px, setPx] = useState<number | null>(() => uiSize(key) ?? null);
  const choose = useCallback(
    (next: number) => {
      const rounded = Math.round(next);
      setPx(rounded);
      saveUiSize(key, rounded);
    },
    [key],
  );
  return [px, choose];
}
