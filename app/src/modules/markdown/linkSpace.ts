/**
 * Space previews a linked file, like Finder's Quick Look (DL-644 item 6).
 *
 * Space has exactly one owner at a time:
 * - a focused Hylla link owns it, for that link, through its own key handler;
 * - with nothing focused (focus on the page body), the Hylla link under the
 *   pointer owns it, through the one document listener here;
 * - any other focused element keeps its own Space: a field types a space, a
 *   button presses, a summary folds, a terminal gets the key. So a hovered
 *   link never takes a Space a person meant for what they are in.
 *
 * The document listener stands aside for a Space someone already took, for a
 * held key's repeats, for a key mid-composition, and inside any dialog, so
 * the Space that closes a preview can never open one again.
 */

import {
  type KeyboardEvent,
  type RefCallback,
  useCallback,
  useRef,
} from "react";

/** How a preview was asked for, which decides where focus goes after. */
export type PreviewHow = "focus" | "hover";

/** Opens the preview of one link, from the element that asked. */
export type LinkPreview = (from: HTMLElement, how: PreviewHow) => void;

const PREVIEWS = new WeakMap<Element, { current: LinkPreview | null }>();
/** The mark on every element that previews on Space. */
const MARK = "data-hylla-preview";
let hovered: Element | null = null;
let installed = false;

function linkAt(target: EventTarget | null): Element | null {
  return target instanceof Element ? target.closest(`[${MARK}]`) : null;
}

function onPointerOver(e: PointerEvent): void {
  const link = linkAt(e.target);
  if (link !== null && PREVIEWS.get(link)?.current) hovered = link;
}

function onPointerOut(e: PointerEvent): void {
  if (hovered === null || linkAt(e.target) !== hovered) return;
  const to = e.relatedTarget;
  if (to instanceof Node && hovered.contains(to)) return;
  hovered = null;
}

/** Space alone: a chord is someone else's shortcut. */
function isPlainSpace(e: {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
}): boolean {
  return e.key === " " && !e.metaKey && !e.ctrlKey && !e.altKey;
}

function nothingFocused(): boolean {
  const at = document.activeElement;
  return at === null || at === document.body || at === document.documentElement;
}

function insideDialog(target: EventTarget | null): boolean {
  return (
    target instanceof Element &&
    target.closest('[role="dialog"], [role="alertdialog"], dialog') !== null
  );
}

function onDocumentKeyDown(e: globalThis.KeyboardEvent): void {
  if (!isPlainSpace(e) || e.defaultPrevented || e.repeat || e.isComposing) {
    return;
  }
  if (insideDialog(e.target) || !nothingFocused()) return;
  const link = hovered;
  if (link === null || !link.isConnected) return;
  const preview = PREVIEWS.get(link)?.current;
  if (!preview) return;
  e.preventDefault();
  preview(link as HTMLElement, "hover");
}

/**
 * Bubble phase on the document, so every element's own handler (React's sit
 * on the root and on portal hosts, below the document) has had the key first.
 */
function install(): void {
  if (installed || typeof document === "undefined") return;
  installed = true;
  document.addEventListener("pointerover", onPointerOver);
  document.addEventListener("pointerout", onPointerOut);
  document.addEventListener("keydown", onDocumentKeyDown);
}

/** Forgets the hovered link: a closed preview, so a held pointer opens none. */
export function forgetHovered(): void {
  hovered = null;
}

/**
 * What a Hylla link spreads on its element to preview on Space: focused, by
 * its own key handler; hovered with nothing focused, by the document's. With
 * no `preview` it previews nothing and Space stays the link's own.
 */
export function useLinkPreviewKeys(preview: LinkPreview | null): {
  ref: RefCallback<HTMLElement>;
  onKeyDown: (e: KeyboardEvent<HTMLElement>) => void;
  [MARK]?: "";
} {
  // Held in a box the element keeps, so a draw that makes a new opener (a
  // board poll) neither re-registers the link nor forgets it is hovered.
  const box = useRef<LinkPreview | null>(preview);
  box.current = preview;
  const ref = useCallback<RefCallback<HTMLElement>>((el) => {
    if (el === null) return;
    install();
    PREVIEWS.set(el, box);
    return () => {
      PREVIEWS.delete(el);
      if (hovered === el) hovered = null;
    };
  }, []);
  const onKeyDown = useCallback((e: KeyboardEvent<HTMLElement>) => {
    const open = box.current;
    if (open === null || !isPlainSpace(e) || e.nativeEvent.isComposing) return;
    // Taken even when held, so a held Space never scrolls the page behind.
    e.preventDefault();
    if (!e.repeat) open(e.currentTarget, "focus");
  }, []);
  return preview === null ? { ref, onKeyDown } : { ref, onKeyDown, [MARK]: "" };
}
