/**
 * Dragging a selection handle sends the page `touchmove`, and a panel's scroll
 * lock (react-remove-scroll, under every Radix dialog and sheet) cancels each
 * one that would not scroll the panel. A cancelled move never reaches the
 * handle, so inside a card a selection could be started and never widened.
 * The lock means to let these through and misses: it asks whether the
 * selection's anchor contains the touched element, and the anchor is a text
 * node, which contains nothing.
 *
 * While text is selected a moving finger belongs to the selection, so the
 * move is kept from the lock. A surface that takes its own drags is the
 * exception: keeping the move from the lock keeps it from that surface too,
 * so a selection left anywhere on the page would stop a terminal scrolling.
 */

import { OWN_DRAG_ATTR } from "@/modules/terminal/lib/touchScroll";

/** Whether the page holds a selection a handle could be dragging. */
export function hasTextSelection(doc: Document): boolean {
  const selection = doc.getSelection();
  if (selection !== null && !selection.isCollapsed) return true;
  // A field's selection is its own and never shows in the document's.
  const field = doc.activeElement;
  if (
    field instanceof HTMLTextAreaElement ||
    field instanceof HTMLInputElement
  ) {
    try {
      return field.selectionStart !== field.selectionEnd;
    } catch {
      // Input types with no text selection throw on the read.
      return false;
    }
  }
  return false;
}

/** Keeps handle drags from being cancelled; returns the unsubscribe. */
export function keepSelectionDrag(win: Window): () => void {
  const onMove = (e: Event) => {
    const on = e.target;
    if (on instanceof Element && on.closest(`[${OWN_DRAG_ATTR}]`) !== null) {
      return;
    }
    if (hasTextSelection(win.document)) e.stopPropagation();
  };
  // Capture on the window: ahead of the lock, which listens on the document.
  const opts = { capture: true, passive: true } as const;
  win.addEventListener("touchmove", onMove, opts);
  return () => win.removeEventListener("touchmove", onMove, opts);
}
