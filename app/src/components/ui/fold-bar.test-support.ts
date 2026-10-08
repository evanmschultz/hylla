/**
 * Whether the fold holding `el` (its own box, or anything inside it) is
 * open, as its arrow tells a screen reader: the one place the state is
 * said, so a test reads what a person is told.
 */
export function foldOpen(el: Element): boolean {
  const fold = el.closest("[data-fold]") ?? el.querySelector("[data-fold]");
  if (fold === null) throw new Error("not a fold, nor inside one");
  const press = fold.querySelector("[data-fold-press]");
  if (press === null) throw new Error("a fold with no arrow");
  return press.getAttribute("aria-expanded") === "true";
}
