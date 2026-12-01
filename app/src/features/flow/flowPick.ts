/**
 * What is picked in a flow view of the board: the selected card, the pinned
 * card, and what a click or a key does to them. Pure: no DOM, no timer. The
 * view lights the chain of the pinned card, else of the selected one, and
 * dims the rest; nothing happens on hover.
 *
 * - A first click on a card selects it and lights its chain.
 * - A second click on the selected card pins it.
 * - With a pin, a click on another card of the lit chain pins that one
 *   instead; a click on a card outside it selects it and keeps the pin, and
 *   a second click on it pins it.
 * - P toggles the pin of the card it is given, and selects it.
 * - Esc unpins first (the surface's unpin); then Esc, or a click on the
 *   background, clears the selection. Neither clears a pin: with one, the
 *   selection goes back to the pinned card.
 * - Enter or a double click goes in: the card opens. The surface sends a
 *   double click's first click as a click, so a double click on the selected
 *   card pins it before it goes in; going in by a double click takes back the
 *   pin its own click made, and leaves an older pin as it was. Telling a
 *   click from a double click needs no delay: the double click undoes what
 *   its first click did.
 */

export interface FlowPick {
  readonly selected: string | null;
  readonly pinned: string | null;
  /**
   * The card the last event clicked and the pin before it, when that click
   * moved the pin; a double click on that card puts the pin back.
   */
  readonly undo: { readonly id: string; readonly pinned: string | null } | null;
}

export const NO_PICK: FlowPick = { selected: null, pinned: null, undo: null };

export type FlowPickEvent =
  /** A click on a card; `lit` is the chain lit when it came. */
  | {
      readonly kind: "click";
      readonly id: string;
      readonly lit: ReadonlySet<string> | null;
    }
  /** A double click on a card. */
  | { readonly kind: "double"; readonly id: string }
  /** Enter on a card. */
  | { readonly kind: "enter"; readonly id: string }
  /** P on a card. */
  | { readonly kind: "pin"; readonly id: string }
  /** The surface's unpin: Esc with a pin. */
  | { readonly kind: "unpin" }
  /** Esc with no pin. */
  | { readonly kind: "escape" }
  | { readonly kind: "background" };

/** The pick after an event, and the card to open, if the event goes in. */
export interface FlowPickStep {
  readonly pick: FlowPick;
  readonly open: string | null;
}

export function flowPickStep(
  pick: FlowPick,
  event: FlowPickEvent,
): FlowPickStep {
  const { selected, pinned } = pick;
  const to = (next: Omit<FlowPick, "undo">, undo: FlowPick["undo"] = null) => ({
    pick: { ...next, undo },
    open: null,
  });
  switch (event.kind) {
    case "click": {
      const { id, lit } = event;
      if (id === pinned) return to({ selected: id, pinned });
      if (selected === id || (pinned !== null && lit?.has(id) === true))
        return to({ selected: id, pinned: id }, { id, pinned });
      return to({ selected: id, pinned });
    }
    case "double": {
      const { id } = event;
      const back = pick.undo?.id === id ? pick.undo.pinned : pinned;
      return { pick: { selected: id, pinned: back, undo: null }, open: id };
    }
    case "enter":
      return { pick: { selected, pinned, undo: null }, open: event.id };
    case "pin":
      return pinned === event.id
        ? to({ selected: event.id, pinned: null })
        : to({ selected: event.id, pinned: event.id });
    case "unpin":
      return to({ selected, pinned: null });
    case "escape":
    case "background":
      return to({ selected: pinned, pinned });
  }
}

/**
 * The pick kept on a new graph: a card the graph no longer holds is let go,
 * and with nothing selected the graph's focus card is.
 */
export function keepFlowPick(
  pick: FlowPick,
  holds: (id: string) => boolean,
  focus: string | null,
): FlowPick {
  const pinned =
    pick.pinned !== null && holds(pick.pinned) ? pick.pinned : null;
  const selected =
    pick.selected !== null && holds(pick.selected)
      ? pick.selected
      : (pinned ?? focus);
  if (selected === pick.selected && pinned === pick.pinned) return pick;
  return { selected, pinned, undo: null };
}
