/**
 * What is wrong with the first line of one thread item (a comment, a reply,
 * a question), as drawn: author words running under a control, past the
 * item's edge, a control left of the fold arrow that leads them, the arrow
 * alone on a line, or a fold button that is not the size of the whole line
 * (DL-564). Empty when nothing is.
 *
 * It measures the words themselves, each line box of them, never the box
 * that holds them: a word too long for its room overflows that box and is
 * drawn under its neighbour while the box itself stays clear.
 *
 * Self-contained, so it runs in a page as it is: Playwright's `evaluate`
 * and the real app's WebDriver both send its source.
 */
export function entryHeadClashes(entry: Element): string[] {
  // The line's one button saying whether it is open is the size of the
  // whole line; the arrow is a drawing at its end.
  const press = entry.querySelector("[data-fold-press]");
  if (press === null) return ["no fold button"];
  const head = press.closest("[data-fold-bar]");
  const by = head?.querySelector("p");
  if (head == null || by == null) return ["no author line under the button"];
  const arrow = head.querySelector("[data-fold-arrow]");
  if (arrow === null) return ["no fold arrow drawn"];
  const range = document.createRange();
  range.selectNodeContents(by);
  const words = [...range.getClientRects()].filter(
    (r) => r.width > 0 && r.height > 0,
  );
  if (words.length === 0) return ["no author words drawn"];
  // The line's own controls: every button but the one over the line.
  const controls = [...head.querySelectorAll("button")]
    .filter((b) => b !== press)
    .map((b) => ({
      name: b.getAttribute("aria-label") ?? b.textContent ?? "",
      box: b.getBoundingClientRect(),
    }));
  const item = entry.getBoundingClientRect();
  const clashes: string[] = [];
  const near = 0.5;
  const line = head.getBoundingClientRect();
  const over = press.getBoundingClientRect();
  if (
    Math.abs(over.left - line.left) > near ||
    Math.abs(over.right - line.right) > near ||
    Math.abs(over.top - line.top) > near ||
    Math.abs(over.bottom - line.bottom) > near
  )
    clashes.push("the fold button is not the size of the whole line");
  for (const w of words) {
    for (const c of controls) {
      const across =
        Math.min(w.right, c.box.right) - Math.max(w.left, c.box.left);
      const down =
        Math.min(w.bottom, c.box.bottom) - Math.max(w.top, c.box.top);
      if (across > near && down > near)
        clashes.push(
          `words ${Math.round(w.left)}-${Math.round(w.right)} under "${c.name}" ${Math.round(c.box.left)}-${Math.round(c.box.right)}`,
        );
    }
    if (w.right > item.right + near || w.left < item.left - near)
      clashes.push(
        `words ${Math.round(w.left)}-${Math.round(w.right)} out of the item ${Math.round(item.left)}-${Math.round(item.right)}`,
      );
  }
  // The arrow leads the line's controls: one on its line sits right of it,
  // and where they wrap, they wrap under it, so it never stands alone.
  const a = arrow.getBoundingClientRect();
  const across = (r: DOMRect) => a.top < r.bottom && r.top < a.bottom;
  for (const c of controls)
    if (across(c.box) && c.box.left < a.right - near)
      clashes.push(`"${c.name}" left of the fold arrow`);
  if (!words.some(across) && !controls.some((c) => across(c.box)))
    clashes.push("the fold arrow alone on its line");
  if (a.right > item.right + near)
    clashes.push("the fold arrow out of the item");
  return clashes;
}
