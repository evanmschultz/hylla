import { AxeBuilder } from "./a11y-scan";
import { ORCH, ownCard } from "./board-own-card";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
import { workWrite } from "./work-writes";

for (const [kind, label] of [
  ["constitution", "Constitution"],
  ["skill", "Skill"],
] as const) {
  test(`declared ${kind} stays named after reload`, async ({ page }, info) => {
    const errors = collectBrowserErrors(page);
    const card = ownCard(info, `kind-${kind}`, {
      column: "backlog",
      title: `${label} rules`,
      body: "A declared kind remains readable without colour.",
    });
    workWrite("hylla_card_style", {
      card_key: card.key,
      author: ORCH,
      kind,
    });
    await page.goto("/kanban.html");
    const tile = page.locator(`[data-board-card-id="${card.id}"]`);
    // The kind is named in the card's header, beside its title button.
    const kindName = page
      .locator("[data-card-header]", { has: tile })
      .getByText(label, { exact: true });
    await expect(tile).toBeVisible({ timeout: 30_000 });
    await tile.scrollIntoViewIfNeeded();
    await expect(kindName).toHaveText(label);
    await page.reload();
    await expect(tile).toBeVisible({ timeout: 30_000 });
    await tile.scrollIntoViewIfNeeded();
    await expect(kindName).toHaveText(label);
    expect(
      await page.evaluate(
        () =>
          document.documentElement.scrollWidth <=
          document.documentElement.clientWidth,
      ),
    ).toBe(true);
    const a11y = await new AxeBuilder({ page })
      .include(`[data-board-card-id="${card.id}"]`)
      .analyze();
    expect(a11y.violations).toEqual([]);
    await page.screenshot({ path: info.outputPath(`${kind}.png`) });
    expect(errors).toEqual([]);
  });
}
