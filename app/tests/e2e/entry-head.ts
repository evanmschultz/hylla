/**
 * What is wrong with the first line of one thread item (a comment, a reply,
 * a question), as drawn: author words running under a control, past the
 * item's edge, or a control left of the fold arrow. Empty when nothing is.
 *
 * It measures the words themselves, each line box of them, never the box
 * that holds them: a word too long for its room overflows that box and is
 * drawn under its neighbour while the box itself stays clear.
 *
 * Self-contained, so it runs in a page as it is: Playwright's `evaluate`
 * and the real app's WebDriver both send its source.
 */
export function entryHeadClashes(entry: Element): string[] {
  // The fold arrow is the line's one button saying whether it is open.
  const arrow = entry.querySelector("button[aria-expanded]");
  if (arrow === null) return ["no fold arrow"];
  let head = arrow.parentElement;
  while (head !== null && head.querySelector("p") === null)
    head = head.parentElement;
  const by = head?.querySelector("p");
  if (head == null || by == null) return ["no author line by the arrow"];
  const range = document.createRange();
  range.selectNodeContents(by);
  const words = [...range.getClientRects()].filter(
    (r) => r.width > 0 && r.height > 0,
  );
  if (words.length === 0) return ["no author words drawn"];
  const controls = [...head.querySelectorAll("button")].map((b) => ({
    name: b.getAttribute("aria-label") ?? b.textContent ?? "",
    box: b.getBoundingClientRect(),
  }));
  const item = entry.getBoundingClientRect();
  const clashes: string[] = [];
  const near = 0.5;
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
  const end = arrow.getBoundingClientRect().right;
  for (const c of controls)
    if (c.box.right > end + near)
      clashes.push(`"${c.name}" right of the fold arrow`);
  if (end > item.right + near) clashes.push("the fold arrow out of the item");
  return clashes;
}
