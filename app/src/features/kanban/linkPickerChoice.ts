import { type RefObject, useLayoutEffect, useRef } from "react";

/** The page the picker shows: `q` the words it answers, `k` the list. */
type Shown = { q: string; k: string } | null;

/**
 * Moves the picker's chosen row to the first, by cmdk's own Home key, so
 * Return picks what is seen and the combobox names it. A page for new words,
 * or of another list, always does: cmdk chose a row for the old rows, and
 * the first row is the best match. More rows on the same page, or a row
 * refused at the pick, keep a choice still on the list.
 */
export function useFirstRowOnNewWords(
  input: RefObject<HTMLInputElement | null>,
  shown: Shown,
  gone: ReadonlySet<string>,
): void {
  const seen = useRef<Shown>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs as the rows shown change.
  useLayoutEffect(() => {
    const field = input.current;
    if (shown === null || field === null) return;
    const fresh = seen.current?.q !== shown.q || seen.current?.k !== shown.k;
    seen.current = shown;
    const active = field.getAttribute("aria-activedescendant");
    const list = document.getElementById(
      field.getAttribute("aria-controls") ?? "",
    );
    const row = active === null ? null : document.getElementById(active);
    if (!fresh && row !== null && list?.contains(row)) return;
    field.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Home", bubbles: true }),
    );
  }, [shown, gone]);
}
