import { type RefObject, useLayoutEffect } from "react";

/** The page the picker shows: `q` the words it answers, `k` the list. */
type Shown = { q: string; k: string } | null;

/**
 * cmdk chooses its first row as the query changes, before the page for that
 * query lands; once it has, a choice no longer on the list is moved to the
 * first row, by cmdk's own Home key, so Return picks what is seen and the
 * combobox names it. A row refused at the pick leaves the list too.
 */
export function useFirstRowOnNewWords(
  input: RefObject<HTMLInputElement | null>,
  shown: Shown,
  gone: ReadonlySet<string>,
): void {
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs as the rows shown change.
  useLayoutEffect(() => {
    const field = input.current;
    if (shown === null || field === null) return;
    const active = field.getAttribute("aria-activedescendant");
    const list = document.getElementById(
      field.getAttribute("aria-controls") ?? "",
    );
    const row = active === null ? null : document.getElementById(active);
    if (row !== null && list?.contains(row)) return;
    field.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Home", bubbles: true }),
    );
  }, [shown, gone]);
}
