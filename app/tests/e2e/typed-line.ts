/**
 * What of the line being typed in a pinned box, and of its Send, is out of
 * sight: each must sit inside the card, its pinned area and the window, and
 * be drawn on top. The caret's line is the box's last line: the caret is at
 * the end of the text, and a box past its most lines scrolls its text to the
 * caret. Empty when both show.
 *
 * Self-contained, so it runs in a page as it is: Playwright's `evaluate` and
 * the real app's WebDriver both send its source.
 */
export function typedLineFaults(form: Element): string[] {
  const dock = form.closest("[data-card-dock]");
  const card = form.closest('[data-testid="kanban-card-detail"]');
  const box = form.querySelector("textarea");
  const send = form.querySelector<HTMLButtonElement>(
    '[data-composer-send-row] button[type="submit"]',
  );
  if (dock === null || card === null || box === null || send === null)
    return ["the pinned box is not all there"];
  const a = dock.getBoundingClientRect();
  const c = card.getBoundingClientRect();
  const top = Math.max(a.top, c.top, 0);
  const bottom = Math.min(a.bottom, c.bottom, window.innerHeight);
  const s = getComputedStyle(box);
  const b = box.getBoundingClientRect();
  const lineBottom = b.bottom - Number.parseFloat(s.paddingBottom);
  const line = {
    top: lineBottom - Number.parseFloat(s.lineHeight),
    bottom: lineBottom,
  };
  const r = send.getBoundingClientRect();
  const faults: string[] = [];
  const where = `in ${Math.round(top)}-${Math.round(bottom)}`;
  if (line.top < top - 1 || line.bottom > bottom + 1)
    faults.push(
      `the typed line at ${Math.round(line.top)}-${Math.round(line.bottom)} ${where}`,
    );
  if (r.top < top - 1 || r.bottom > bottom + 1)
    faults.push(
      `Send at ${Math.round(r.top)}-${Math.round(r.bottom)} ${where}`,
    );
  const hit = (x: number, y: number, el: Element) => {
    const h = document.elementFromPoint(x, y);
    return h !== null && el.contains(h);
  };
  if (!hit(b.left + b.width / 2, (line.top + line.bottom) / 2, box))
    faults.push("the typed line is covered");
  // The caret at the end of the text is on that line only where the box's
  // own text is scrolled to its end.
  if (
    box.selectionEnd === box.value.length &&
    box.scrollTop + box.clientHeight < box.scrollHeight - 1
  )
    faults.push(
      `the box's text scrolled to ${Math.round(box.scrollTop)} of ${box.scrollHeight - box.clientHeight}, the caret's line out of sight`,
    );
  // A disabled button takes no pointer, so it cannot be hit-tested.
  if (!send.disabled && !hit(r.left + r.width / 2, r.top + r.height / 2, send))
    faults.push("Send is covered");
  return faults;
}

/**
 * What of the open card's thread shows beside its "New comment" button, on
 * the button's own line: points across the thread's whole width, each of
 * which must land on the band the button sits in, never on a comment. Empty
 * when nothing does.
 *
 * Self-contained, as `typedLineFaults` is.
 */
export function threadBesideNewComment(button: Element): string[] {
  const scroller = button.closest('[data-testid="kanban-card-body"]');
  if (scroller === null) return ["the button is not in the thread"];
  const r = button.getBoundingClientRect();
  const left = scroller.getBoundingClientRect().left + scroller.clientLeft;
  const width = scroller.clientWidth;
  const seen: string[] = [];
  for (const y of [r.top + 1, r.top + r.height / 2, r.bottom - 1])
    for (let i = 0; i <= 20; i++) {
      const x = left + 1 + ((width - 2) * i) / 20;
      const hit = document.elementFromPoint(x, y);
      if (hit !== null && hit.closest("[data-entry-id]") !== null)
        seen.push(`a comment at ${Math.round(x)},${Math.round(y)}`);
    }
  return seen;
}
