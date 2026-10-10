import { fireEvent, screen, within } from "@testing-library/react";

/**
 * Does `item` among a card's named actions as a keyboard does (DL-605 item
 * 2): "Archive…" and "Delete…" are buttons of their own; a move ("Move right
 * to Done", "Move left") is a row of the Move menu; anything else is a
 * column, in the window the menu's "Move to…" opens.
 *
 * @param scope where the card is, when more than one card is on screen
 */
export async function pickCardAction(
  item: string,
  scope: HTMLElement = document.body,
): Promise<void> {
  const own = within(scope).queryByRole("button", { name: item });
  if (own !== null && (item === "Archive…" || item === "Delete…")) {
    fireEvent.click(own);
    return;
  }
  fireEvent.keyDown(within(scope).getByRole("button", { name: "Move" }), {
    key: "Enter",
  });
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
