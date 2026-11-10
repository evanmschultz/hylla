import { waitFor } from "@testing-library/react";
import { expect } from "vitest";

/**
 * Waits until the [[ picker's list answers the words typed in `input` and
 * its chosen row names `title`. The picker asks only once the query rests,
 * and until then it keeps the older list on screen, marked busy, and holds a
 * Return pressed on it for the typed list; a row of that older list can
 * already name `title`, so the chosen row alone does not show the typed list
 * has landed.
 */
export async function waitForTypedList(
  input: HTMLInputElement,
  title: string,
): Promise<void> {
  await waitFor(() => {
    const list = document.getElementById(
      input.getAttribute("aria-controls") ?? "",
    );
    expect(list).not.toBeNull();
    expect(list?.getAttribute("aria-busy")).not.toBe("true");
    expect(
      document.getElementById(input.getAttribute("aria-activedescendant") ?? "")
        ?.textContent,
    ).toContain(title);
  });
}
