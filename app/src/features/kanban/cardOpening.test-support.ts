import { fireEvent, screen, within } from "@testing-library/react";

/**
 * Opens a part of the open card the way a person does, by its fold: a card
 * opens on its last comment or its Details, everything else folded (DL-613).
 *
 * @param what the fold's name, as its arrow says it: "linked files" for
 *   "Show linked files"
 * @param scope where to look, the whole page when left out
 */
export function unfold(what: string, scope?: HTMLElement): void {
  const where = scope === undefined ? screen : within(scope);
  fireEvent.click(where.getByRole("button", { name: `Show ${what}` }));
}
