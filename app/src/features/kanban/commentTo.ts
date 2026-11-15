/**
 * Who an open card's comment box goes to, once something changed it from the
 * card's default. Held on screen as well as kept on the device: while this
 * device's drafts are still opening, or did not open, the store takes no
 * write, and what the box shows and sends must not go back to the default.
 */

import {
  type FieldSet,
  fieldPaused,
  installedDeviceDrafts,
  useBoxChanges,
} from "@/lib/fieldDraft";
import type { KanbanCard, KanbanFreeCard } from "@/lib/hylla";
import { useEffect, useRef, useState } from "react";
import { claimPick } from "./keptPick";
import {
  commentToKey,
  type KeptRecipients,
  keepRecipients,
  keepTo,
  readKept,
} from "./keptRecipients";
import { lastRecipientsChange } from "./recipients";

/**
 * One card's To as last set here; `kept: null` is back to the default.
 * `typed: false` is the page's, as a board draft taken in or the To a send
 * leaves: like the text it came with, it gives way to what the store keeps
 * once the store opens, unless the person typed in the box since (`claim`).
 * A send while the store is shut so takes away no To kept from before,
 * which the person never saw: like the text kept with it, it shows again.
 */
interface Shown {
  kept: KeptRecipients | null;
  typed: boolean;
}

const same = (a: KeptRecipients | null, b: KeptRecipients | null): boolean =>
  JSON.stringify(a) === JSON.stringify(b);

/**
 * The open card's kept To, its setter, and `claim`. The setter's `on` is the
 * card as the names were set on it: what it had seen then. Another card reads
 * its own; a card with nothing set here reads what the store keeps.
 */
export function useCommentTo(
  cardId: string | null,
): [
  KeptRecipients | null,
  (
    on: KanbanCard | KanbanFreeCard,
    names: readonly string[] | null,
    how?: FieldSet,
  ) => void,
  (on: string) => void,
] {
  // The store is read at every draw: a value the compiler kept would be an
  // old one once the store opens or another box writes it.
  "use no memo";
  const [shown, setShown] = useState<ReadonlyMap<string, Shown>>(new Map());
  const here = cardId === null ? undefined : shown.get(cardId);
  const key = commentToKey(cardId ?? "");
  // Drawn again once, when a box seen closed opens. Any other change of the
  // box is this page's own write, which may come while a form is drawing.
  const closed = useRef(false);
  if (fieldPaused(key)) closed.current = true;
  const [opened, setOpened] = useState(0);
  const seeOpen = (): void => {
    if (!closed.current || fieldPaused(key)) return;
    closed.current = false;
    setOpened((n) => n + 1);
  };
  useBoxChanges(key, seeOpen);
  // A box that opened between a draw and the listener's start told no one.
  useEffect(seeOpen);
  // Once the store can take it, the person's To goes over what it held, as
  // typed words do, and the page's gives way to it. The store then holds the
  // card's To, and is read again.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `opened` is the store's change
  useEffect(() => {
    if (cardId === null || here === undefined || fieldPaused(key)) return;
    if (here.typed && !same(readKept(key), here.kept))
      keepRecipients(key, here.kept?.names ?? null, here.kept?.seen ?? null);
    if (here.typed && !same(readKept(key), here.kept)) return;
    setShown((was) => {
      const next = new Map(was);
      next.delete(cardId);
      return next;
    });
  }, [cardId, here, key, opened]);
  const set = (
    on: KanbanCard | KanbanFreeCard,
    names: readonly string[] | null,
    how?: FieldSet,
  ): void => {
    const seen = lastRecipientsChange(on);
    const next: Shown = {
      kept: names === null ? null : { names: [...names], seen },
      typed: how?.typed !== false,
    };
    // Held past this card's closing while the store cannot take it.
    keepTo(commentToKey(on.id), next.kept, next.typed);
    setShown((was) => new Map(was).set(on.id, next));
  };
  // The person typed in the box: words they can send go to the To shown with
  // them, so names the page set are theirs now, and are kept as theirs. The
  // default shown while the store is shut is no pick of theirs: a To kept
  // from before, which they never saw, is not taken away by their typing.
  const claim = (on: string): void => {
    claimPick(commentToKey(on));
    setShown((was) => {
      const it = was.get(on);
      if (it === undefined || it.typed || it.kept === null) return was;
      return new Map(was).set(on, { kept: it.kept, typed: true });
    });
  };
  // The page's To gives way in the draw that finds the box open, with the
  // kept text and links that draw shows, so the box never shows one copy's
  // words with another's To. The effect above then lets it go.
  const mine =
    here !== undefined &&
    (here.typed || installedDeviceDrafts() === null || fieldPaused(key));
  const kept = cardId === null ? null : mine ? here.kept : readKept(key);
  return [kept, set, claim];
}
