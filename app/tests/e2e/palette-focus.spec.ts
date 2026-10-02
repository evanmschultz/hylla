import { expect, test } from "@playwright/test";
import { collectConsoleErrors } from "./console-collectors";
import { openCommandPalette } from "./palette";
import { installTauriShellBridge } from "./tauri-shell-bridge";

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** The palette's field. Its id is minted per mount, so it is found by slot. */
const FIELD = '[data-slot="command-input"]';

/**
 * A person opens the palette and types at once. Focus handed away from the
 * field and back selects what is already in it, so the next key replaces it:
 * the field must take focus once and never lose it while the palette is open.
 */
test("the palette takes focus once and keeps every key typed into it", async ({
  page,
}) => {
  const consoleErrors = collectConsoleErrors(page);
  await page.addInitScript((field) => {
    const seen: string[] = [];
    (window as unknown as { __paletteFocus: string[] }).__paletteFocus = seen;
    for (const type of ["focusin", "focusout"])
      document.addEventListener(
        type,
        (e) => {
          if ((e.target as Element).matches(field)) seen.push(type);
        },
        true,
      );
  }, FIELD);
  await installTauriShellBridge(page, BACKEND, {});
  await page.goto("/", { waitUntil: "load" });
  await expect(
    page.getByRole("heading", { name: "Hylla", level: 1 }),
  ).toBeVisible();

  await openCommandPalette(page);
  const field = page.getByRole("dialog").getByRole("combobox");
  await expect(field).toBeFocused();
  await page.keyboard.type("A");
  // Where the palette came from a menu, the menu's last act on closing is to
  // hand focus to its button. By its slot, not its role: the open palette
  // hides everything behind it from role queries.
  await expect(page.locator('[data-slot="dropdown-menu-content"]')).toHaveCount(
    0,
  );
  await page.keyboard.type("I");

  await expect(field).toHaveValue("AI");
  expect(
    await page.evaluate(
      () => (window as unknown as { __paletteFocus: string[] }).__paletteFocus,
    ),
  ).toEqual(["focusin"]);
  expect(consoleErrors, consoleErrors.join("\n")).toEqual([]);
});
