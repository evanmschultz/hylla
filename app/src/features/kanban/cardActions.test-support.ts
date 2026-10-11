import { fireEvent, screen, within } from "@testing-library/react";

/**
 * Does `item` among a card's actions as a keyboard does (DL-610 item 1): the
 * one "⋯" at the right of the card's bar opens the list; "Archive…",
 * "Delete…" and a move ("Move right to Done", "Move left") are rows of it;
 * anything else is a column, in the window its "Move to…" opens.
 *
 * @param scope where the card is, when more than one card is on screen
 */
export async function pickCardAction(
  item: string,
  scope: HTMLElement = document.body,
): Promise<void> {
  fireEvent.keyDown(
    within(scope).getByRole("button", { name: "Card actions" }),
    { key: "Enter" },
  );
  const menu = await screen.findByRole("menu");
  const row = within(menu).queryByRole("menuitem", { name: item });
  if (row !== null) {
    fireEvent.click(row);
    return;
  }
  fireEvent.click(within(menu).getByRole("menuitem", { name: "Move to…" }));
  const columns = await screen.findByTestId("kanban-card-move-to");
  fireEvent.click(within(columns).getByRole("button", { name: item }));
}
