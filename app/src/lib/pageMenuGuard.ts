/**
 * WebKit's page menu offers Reload and browser-page items that mean nothing in
 * an app window; a reload also drops unsaved editor state and any shell a
 * private tab holds. Bubble phase, never capture: Radix menus skip an event that is
 * already prevented, so they must see it first. Text fields keep their native
 * Cut/Copy/Paste menu, and so does text a person selected in a readable region
 * (`data-readable`): a right-click on a selection gets WebKit's selection menu
 * (Copy, Look Up, Share), which has no Reload.
 */
export function suppressPageMenu(e: Event): void {
  const t = e.target;
  if (
    t instanceof Element &&
    t.closest("input, textarea, [contenteditable='true']")
  ) {
    return;
  }
  if (onSelectedReadableText(e)) return;
  e.preventDefault();
}

/**
 * True when the click lands on the selection itself. A click beside it gets
 * WebKit's page menu, Reload included, even with text selected elsewhere.
 */
function onSelectedReadableText(e: Event): boolean {
  const t = e.target;
  if (!(e instanceof MouseEvent) || !(t instanceof Element)) return false;
  if (!t.closest("[data-readable]")) return false;
  const sel = t.ownerDocument.getSelection();
  if (!sel || sel.isCollapsed) return false;
  for (let i = 0; i < sel.rangeCount; i++) {
    for (const r of Array.from(sel.getRangeAt(i).getClientRects())) {
      if (
        e.clientX >= r.left &&
        e.clientX <= r.right &&
        e.clientY >= r.top &&
        e.clientY <= r.bottom
      ) {
        return true;
      }
    }
  }
  return false;
}

/** Returns the uninstaller. */
export function installPageMenuGuard(doc: Document): () => void {
  doc.addEventListener("contextmenu", suppressPageMenu);
  return () => doc.removeEventListener("contextmenu", suppressPageMenu);
}
