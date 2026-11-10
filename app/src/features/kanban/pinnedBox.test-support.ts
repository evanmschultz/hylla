import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { expect } from "vitest";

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

/**
 * Who `form`'s text goes to, as its "To" row carries the names, however the
 * row is drawn: chips, or one line naming everyone.
 */
export function toNames(form: HTMLElement): string[] {
  const row = within(form).getByRole("group", { name: "To" });
  return JSON.parse(row.dataset.recipients ?? "null") as string[];
}

/**
 * Ticks or unticks `name` in `form`'s list of who gets it, by the key, as a
 * keyboard person does, then shuts the list. The list is reached from
 * whichever "To" control is drawn: the line naming everyone, which takes the
 * row's place where it has no room (a test's page lays nothing out), or Add.
 */
export async function toggleTo(form: HTMLElement, name: string): Promise<void> {
  const opener =
    within(form).queryAllByTestId("composer-to-line")[0] ??
    within(form).getByRole("button", { name: "Add recipient" });
  fireEvent.keyDown(opener, { key: "Enter" });
  const menu = await screen.findByRole("menu");
  fireEvent.click(within(menu).getByRole("menuitemcheckbox", { name }));
  fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
}
