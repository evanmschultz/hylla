import { fireEvent, screen, within } from "@testing-library/react";

/**
 * Opens a card's one "Card actions" control as a keyboard does and picks
 * `item` in its menu: a plain row ("Delete…", "Move right to Done"), or a
 * column, in the window "Move to…" opens.
 *
 * @param scope where the card is, when more than one control is on screen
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
