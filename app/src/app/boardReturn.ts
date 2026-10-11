/**
 * The way back from a card a tapped push or a bell row opened, on the
 * desktop: ‹ returns to wherever the person was. The
 * board is a view there, not a tab, so bringing it forward changed where it
 * stands: it came out of a minimized edge, opened in the main area, or took
 * its sidebar's place. Going back undoes exactly what the push changed and
 * nothing the person changed since.
 */

/** Where the board stands on the desktop at one moment. */
export interface BoardPlace {
  /** Open in the main area, minimized or not. */
  inMain: boolean;
  /** Folded to its edge in the main area. */
  minimized: boolean;
  /** The view its sidebar shows; `null` while that sidebar is folded. */
  sidebarShows: string | null;
}

/** One change that puts back what the board's coming forward covered. */
export type ReturnStep =
  | { kind: "close-main" }
  | { kind: "minimize" }
  | { kind: "sidebar"; show: string | null };

/**
 * What to undo, given where the board stood as the push arrived and where it
 * stands as the card closes. A change the push did not make is left alone: a
 * board the person has since moved stays where they put it.
 *
 * @param board the board's own view id
 */
export function returnSteps(
  before: BoardPlace,
  now: BoardPlace,
  board: string,
): ReturnStep[] {
  const steps: ReturnStep[] = [];
  if (!before.inMain && now.inMain) steps.push({ kind: "close-main" });
  else if (before.minimized && now.inMain && !now.minimized)
    steps.push({ kind: "minimize" });
  if (before.sidebarShows !== board && now.sidebarShows === board)
    steps.push({ kind: "sidebar", show: before.sidebarShows });
  return steps;
}

/** A list or dialog a control opens, named by that control while open. */
const LAYER = '[role="dialog"][id], [role="menu"][id], [role="listbox"][id]';

/**
 * Where focus goes back to once the way back is taken, given what held it as
 * the push arrived: that control, or, for a row of a list a control opened
 * (the bell's), the control itself. The list closes as its row is pressed,
 * and focus sent back to the row would land on the page's body, where a
 * keyboard or screen reader user is lost.
 *
 * @returns `null` when focus was on the page itself: nothing to go back to
 */
export function focusToReturnTo(active: Element | null): HTMLElement | null {
  if (!(active instanceof HTMLElement) || active === document.body) return null;
  const layer = active.closest<HTMLElement>(LAYER);
  if (layer === null) return active;
  const opener = document.querySelector<HTMLElement>(
    `[aria-controls="${CSS.escape(layer.id)}"]`,
  );
  return opener ?? active;
}

/**
 * {@link focusToReturnTo} for a push read after the control that made it
 * went: a bell row closes its list as it is pressed, and focus falls to the
 * page before the push reaches the board. `remembered` is
 * {@link focusToReturnTo} of what last took focus, read as it took it: the
 * list is named by its opener only while it is open.
 *
 * Focus can also still be IN the list as it closes: WebKit, the desktop
 * app's engine, focuses no button on a click, so the list itself holds focus
 * and stays on the page while it fades, no longer named by its opener. Sent
 * back there, focus would fall to the page; the remembered opener is used.
 */
export function focusBeforePush(
  active: Element | null,
  remembered: HTMLElement | null,
): HTMLElement | null {
  const onPage = active === null || active === document.body;
  if (onPage) return remembered;
  const back = focusToReturnTo(active);
  const stranded = back !== null && back.closest(LAYER) !== null;
  return stranded && remembered?.isConnected ? remembered : back;
}
