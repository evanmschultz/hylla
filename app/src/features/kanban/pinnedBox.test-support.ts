import { fireEvent, within } from "@testing-library/react";

/**
 * Opens a card's pinned reply or comment box as the person does, by its
 * label line: a card opens with it folded (DL-605 item 3). Does nothing to a
 * box already open, so a test can call it whatever the box was doing.
 *
 * @param scope where the card is, when more than one is on screen
 */
export function openPinnedBox(scope: HTMLElement = document.body): void {
  const press = within(scope).queryByTestId("composer-fold");
  if (press?.getAttribute("aria-expanded") === "false") fireEvent.click(press);
}
