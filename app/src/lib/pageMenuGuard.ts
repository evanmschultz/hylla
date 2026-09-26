/**
 * WebKit's page menu offers Reload, and `main.tsx` runs `pty_close_all` on
 * every load, so one right-click on empty chrome is one click from killing
 * every shell. Bubble phase, never capture: Radix menus skip an event that is
 * already prevented, so they must see it first. Text fields keep their native
 * Cut/Copy/Paste menu.
 */
export function suppressPageMenu(e: Event): void {
  const t = e.target;
  if (
    t instanceof Element &&
    t.closest("input, textarea, [contenteditable='true']")
  ) {
    return;
  }
  e.preventDefault();
}

/** Returns the uninstaller. */
export function installPageMenuGuard(doc: Document): () => void {
  doc.addEventListener("contextmenu", suppressPageMenu);
  return () => doc.removeEventListener("contextmenu", suppressPageMenu);
}
